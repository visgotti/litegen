//! The one way a request reaches a vendor, whatever it asks for: over the
//! deployments of its [`Plan`], one after another, each behind its circuit
//! breaker and its own rate limit, over the keys its provider has
//! ([`super::keys`]), with the retries and the time it has. A request no route
//! names is a plan of one deployment, so all of this holds for it too.

use super::plan::{Deployment, Plan, Reading};
use super::*;
use crate::measures::Outcome;
use crate::providers::{KeyTrouble, Made, VendorJobSink};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// One kind of vendor call, as [`ProxyRouter::dispatch`] makes it.
#[async_trait::async_trait]
pub(super) trait VendorCall: Send + Sync {
    /// What it makes, for the log.
    const MAKES: &'static str;
    type Adapter: ?Sized + Send + Sync;
    /// The request, as the catalog's rows read it.
    type Request: Send + Sync;
    /// What an adapter is handed of it, beside the row.
    type Ready: Send + Sync;
    type Answer: Send;

    /// `provider`'s adapter for this caller: on the org's credential when it
    /// has one for that provider, else the gateway's own instance.
    async fn adapter(registry: &ProviderRegistry, provider: &str, creds: Option<ProviderCredentials>) -> Option<Arc<Self::Adapter>>;

    /// What `adapter` can't work with of what stands beside its key.
    fn settings_fault(adapter: &Self::Adapter) -> Option<String>;

    /// The refusal of `request` on `row` that `provider`'s adapter would make
    /// before it calls its vendor. An adapter the gateway holds no instance of
    /// (an org's own credential serves it) is asked unconfigured: this reads
    /// only the request.
    async fn preflight(_registry: &ProviderRegistry, _provider: &str, _row: &ModelSchema, _request: &Self::Request) -> Result<(), ProviderError> {
        Ok(())
    }

    /// The same of this call, by the `adapter` it is about to go to: for the
    /// row that was asked for, or for `own`, a deployment's.
    fn refusal(&self, _adapter: &Self::Adapter, _own: Option<&Reading<Self::Request>>) -> Result<(), ProviderError> {
        Ok(())
    }

    /// The request, ready for a deployment that runs `reading`'s row in place
    /// of the one that was asked for.
    async fn make_ready(&self, reading: &Reading<Self::Request>) -> Result<Self::Ready, NotReady>;

    /// Send it, once: for the row that was asked for, or for `own`, a
    /// deployment's.
    async fn send(&self, adapter: &Self::Adapter, own: Option<&(&Reading<Self::Request>, Self::Ready)>) -> Result<Self::Answer, ProviderError>;

    /// The provider's key that every try goes out on, when what the request
    /// works on is on that one's account alone. Otherwise each try, its uploads
    /// and polls included, takes the next in turn.
    fn bound_key(&self) -> Option<JobKey> {
        None
    }

    /// Where the adapter records the job its vendor took, on a call that waits
    /// for one.
    fn vendor_job(&self) -> Option<&VendorJobSink> {
        None
    }

    /// How long the caller waits (`Prefer: wait`, `respond-async`), when that
    /// is less than the deployment's time and `adapter` can be asked about a
    /// job of `row`'s again: the job then goes on.
    fn waits(&self, _adapter: &Self::Adapter, _row: &ModelSchema) -> Option<Duration> {
        None
    }
}

/// A request a vendor served.
pub(super) struct Served<'p, C: VendorCall> {
    pub deployment: &'p Deployment<C::Request>,
    /// The row of the deployment's own that ran, and what that was handed.
    pub own: Option<(&'p Reading<C::Request>, C::Ready)>,
    pub adapter: Arc<C::Adapter>,
    /// The provider's key that took it.
    pub key: JobKey,
    pub answer: C::Answer,
}

/// The part of a breaker's name that isn't a model: the gateway's own key.
const GATEWAYS_KEY: &str = "gateway-key";

/// The breaker of `model` at `provider`, the id of the row that runs there. It
/// judges that model alone: a hub serves hundreds, and one that is down, or
/// that one tenant's requests make fail, says nothing of the others.
fn model_breaker(provider: &str, model: &str) -> String {
    format!("{provider}#{model}")
}

/// The breaker of the gateway's own key at `provider`, whatever model it calls:
/// a key that is refused, unpaid or rate-limited is so for all of them, and
/// says nothing of a call on an org's own. Of several keys, all of them.
fn key_breaker(provider: &str) -> String {
    model_breaker(provider, GATEWAYS_KEY)
}

/// Why a deployment on the gateway's key is passed over for an org that may not
/// use it ([`OrgCredentials::alone`]).
fn not_covered() -> Skip {
    Skip::NotConfigured(Some("the gateway's budget for this organization does not cover its use of the gateway's key".to_string()))
}

impl ProxyRouter {
    /// Send `call`, a request for `asked`, over `plan`'s deployments until one
    /// serves it. The next is tried after a failure that may pass, a refusal, a
    /// breaker that is open, a rate limit that is reached, a row that can't run
    /// the request, or a job whose vendor says itself that it came to nothing;
    /// never once a vendor may have made what was asked for.
    pub(super) async fn dispatch<'p, C: VendorCall>(
        &self,
        call: &C,
        asked: &ModelSchema,
        plan: &'p Plan<C::Request>,
        creds: &OrgCredentials,
    ) -> Result<Served<'p, C>, ProxyError> {
        let begun = Instant::now();
        let mut attempts = Attempts::default();
        'next: for place in self.in_order(plan, &asked.id, true) {
            let deployment = &plan.deployments[place];
            let provider = deployment.provider.as_str();
            // The org's credential for this deployment's own provider, never
            // another vendor's; none, and the gateway's key, as a direct
            // request to that provider would (BYO-ROUTE).
            let credential = creds.get(provider);
            let gateways_key = credential.is_none();
            let own_row = deployment.own_row();
            let row = own_row.map_or(asked, |reading| &*reading.schema);
            let said = |why: &Skip| match why {
                // Such a limit is there to be reached.
                Skip::AtItsLimit(_) => {
                    debug!(provider = %provider, model = %row.id, makes = C::MAKES, why = %why.named(provider), "a deployment is passed over")
                }
                _ => warn!(provider = %provider, model = %row.id, makes = C::MAKES, why = %why.named(provider), "a deployment is passed over"),
            };
            if creds.closed_to(provider) {
                let why = not_covered();
                said(&why);
                attempts.passed_over(provider, why);
                continue;
            }
            let adapter = match self.adapter_for::<C>(asked, deployment, credential).await {
                Ok(adapter) => adapter,
                Err(why) => {
                    said(&why);
                    attempts.passed_over(provider, why);
                    continue;
                }
            };
            // What it refuses is never sent, so it takes nothing of the
            // deployment's limit, and no image is read once more for it.
            if let Err(refusal) = call.refusal(&adapter, own_row) {
                said(&Skip::CannotRun(refusal.to_string()));
                attempts.failed(provider, refusal, None);
                continue;
            }
            let mut own = None;
            let mut ring = self.ring_of(provider, &row.id, creds, call.bound_key()).await;
            let mut attempt = 0;

            loop {
                if let (None, Some(reading)) = (&own, own_row) {
                    // For a deployment at its limit every image would be read
                    // once more for nothing, so that is looked at first. It is
                    // only looked at: a request that can't be made ready is
                    // never sent either.
                    let ready = match self.at_its_limit(plan, deployment).await {
                        Some(why) => Err(why),
                        None => call.make_ready(reading).await.map_err(Skip::from),
                    };
                    match ready {
                        Ok(ready) => own = Some((reading, ready)),
                        Err(why) => {
                            said(&why);
                            attempts.passed_over(provider, why);
                            continue 'next;
                        }
                    }
                }
                // Every try is a request to the vendor, whichever key it goes
                // out on, and counts as one.
                if let Err(why) = self.within_rate(plan, deployment).await {
                    if let Some(told) = ring.told() {
                        attempts.failed_on(told.on, provider, told.error, None);
                    } else if attempt == 0 {
                        said(&why);
                        attempts.passed_over(provider, why);
                    }
                    continue 'next;
                }
                if attempt > 0 {
                    info!(provider = %provider, makes = C::MAKES, attempt, "a vendor is asked again");
                }
                plan.chosen.store(place, Ordering::SeqCst);
                if let Some(job) = call.vendor_job() {
                    job.clear();
                }
                let started = Instant::now();
                // The caller waits once, whoever is asked: what an earlier job
                // took of that is gone.
                let waits = call.waits(&adapter, row).map(|wait| wait.saturating_sub(begun.elapsed()));
                let deadline = started + waits.map_or(deployment.timeout, |w| w.min(deployment.timeout));
                let key = ring.next();
                let taken = Arc::new(AtomicBool::new(false));
                let sending = crate::providers::noting_taken_work(taken.clone(), key.scope(call.send(&adapter, own.as_ref())));
                let sending = crate::providers::with_deadline(deadline, sending);
                let counted = |outcome| crate::measures::vendor_call(provider, asked.media_type, gateways_key, outcome, started.elapsed());
                let error = match tokio::time::timeout(deployment.timeout, sending).await {
                    Ok(Ok(answer)) => {
                        counted(Outcome::Ok);
                        self.record_latency(provider, &row.id, started.elapsed().as_millis() as u64);
                        self.record_well(provider, &row.id, gateways_key).await;
                        self.served_on(&ring, &key).await;
                        return Ok(Served { deployment, own, adapter, key, answer });
                    }
                    Ok(Err(ProviderError::Timeout { .. })) | Err(_) => {
                        let job = call.vendor_job().and_then(VendorJobSink::get);
                        // The caller's wait ran out, not this deployment's time,
                        // and the vendor has the job: it runs on, which says
                        // nothing against the vendor.
                        if job.is_some() && waits.is_some_and(|w| (w..deployment.timeout).contains(&started.elapsed())) {
                            counted(Outcome::Ok);
                            info!(provider = %provider, "the caller's wait ran out; the job runs on at its vendor");
                        } else {
                            counted(Outcome::TimedOut);
                            warn!(provider = %provider, makes = C::MAKES, timeout_s = deployment.timeout.as_secs(), "a vendor did not answer in time; it is not asked again");
                            let why = format!("it did not answer within {} s", deployment.timeout.as_secs());
                            self.model_failed(provider, &row.id, LastFailure::NOT_IN_TIME, &why).await;
                        }
                        // Neither retried nor handed to the next deployment: the
                        // vendor may still run, and bill, a job nothing tracks.
                        return Err(ProxyError::VendorTimeout { model: asked.id.clone(), provider: provider.to_string(), vendor_job_id: job });
                    }
                    Ok(Err(e)) => e,
                };
                counted(Outcome::Failed(&error));
                let job = call.vendor_job().and_then(VendorJobSink::get);
                let taken = taken.load(Ordering::SeqCst);
                let made = error.made(taken || job.is_some());
                // Of work the vendor had taken, a refusal says nothing that
                // another key could mend.
                let trouble = KeyTrouble::of(provider, &error).filter(|_| made == Made::Nothing);
                let level = if trouble.is_none() && error.is_about_the_request() { tracing::Level::INFO } else { tracing::Level::WARN };
                crate::util::say_at!(
                    level, provider = %provider, model = %row.id, makes = C::MAKES, key = ring.name_of(&key), trouble = trouble.map(KeyTrouble::as_str),
                    error = %error, retryable = error.is_retryable(), "a vendor call failed"
                );
                if made == Made::Maybe {
                    // The vendor made it, or may have, and bills it: nobody is
                    // sent it too.
                    self.record_failed(provider, &row.id, &error).await;
                    return Err(failure(&asked.id, provider, Some(error), job, taken).on(ring.on(&key)));
                }
                let (passes, error, on) = if let Some(trouble) = trouble {
                    if self.turned_down(&mut ring, &key, trouble, error).await {
                        continue;
                    }
                    // Every key was tried: this is what came of it.
                    let Some(told) = ring.told() else { continue 'next };
                    (told.trouble.passes(), told.error, told.on)
                } else {
                    // What a key in order meets is the answer, whatever the others met.
                    let _ = ring.told();
                    self.record_failed(provider, &row.id, &error).await;
                    (true, error, ring.on(&key))
                };
                let again = passes && self.wait_to_retry(attempt, deployment.max_retries, &error, job.is_some()).await;
                attempts.failed_on(on, provider, error, job);
                if !again {
                    continue 'next;
                }
                ring.waited();
                attempt += 1;
            }
        }
        Err(attempts.into_error(&asked.id))
    }

    /// What `deployment` is called through with `credential` (`None`: the
    /// gateway's own), for a request for `asked`. `Err` is why it is passed
    /// over.
    async fn adapter_for<C: VendorCall>(
        &self,
        asked: &ModelSchema,
        deployment: &Deployment<C::Request>,
        credential: Option<ProviderCredentials>,
    ) -> Result<Arc<C::Adapter>, Skip> {
        let row = match &deployment.row {
            None => asked,
            Some(Ok(own)) => &*own.schema,
            Some(Err(why)) => return Err(Skip::CannotRun(why.clone())),
        };
        if let Some(left) = self.let_be(&deployment.provider, &row.id, credential.is_none()).await {
            return Err(Skip::Open(left));
        }
        let adapter = self.adapter_on::<C>(&deployment.provider, row, credential).await?;
        // It couldn't serve this caller when the request came in, so nothing is
        // held for it.
        if !deployment.in_reach() {
            return Err(Skip::NotConfigured(Some("it was set up while this request was under way".to_string())));
        }
        Ok(adapter)
    }

    /// `provider`'s adapter for a call that runs `row`, on `credential` (`None`:
    /// the gateway's own). `Err` when there is none, or the key has nothing of
    /// what the row needs beside it, or something that can't work.
    pub(super) async fn adapter_on<C: VendorCall>(
        &self,
        provider: &str,
        row: &ModelSchema,
        credential: Option<ProviderCredentials>,
    ) -> Result<Arc<C::Adapter>, Skip> {
        let missing = self.missing_setting(provider, &row.id, row.needs_setting.as_deref(), credential.as_ref()).await;
        let Some(adapter) = C::adapter(&self.registry, provider, credential).await else {
            return Err(self.no_adapter(provider).await);
        };
        missing.or_else(|| C::settings_fault(&adapter)).map_or(Ok(adapter), |why| Err(Skip::NotConfigured(Some(why))))
    }

    /// Why `provider` has no adapter for a caller: it is out of service, or
    /// there is no key to call it with.
    pub(super) async fn no_adapter(&self, provider: &str) -> Skip {
        Skip::NotConfigured(self.registry.why_out(provider).await.map(str::to_string))
    }

    /// How long `model` (the id of the row that runs) is still left alone at
    /// `provider`, a circuit breaker being open: its own there, or for a call
    /// on the gateway's own key that key's.
    pub async fn let_be(&self, provider: &str, model: &str, gateways_key: bool) -> Option<Duration> {
        let its_own = self.circuit_breaker.open_remaining(&model_breaker(provider, model)).await;
        let key = if gateways_key { self.circuit_breaker.open_remaining(&key_breaker(provider)).await } else { None };
        its_own.max(key)
    }

    /// `provider` answered a call that ran `model`.
    async fn record_well(&self, provider: &str, model: &str, gateways_key: bool) {
        if self.circuit_breaker.record_success(&model_breaker(provider, model)).await {
            info!(provider = %provider, model = %model, "a circuit closes: the vendor answers for the model again");
        }
        if gateways_key && self.circuit_breaker.record_success(&key_breaker(provider)).await {
            info!(provider = %provider, "a circuit closes: the vendor takes the gateway's own key again");
        }
    }

    /// One more failure in a row of `model` at `provider`: the `last`, and `why`.
    async fn model_failed(&self, provider: &str, model: &str, last: LastFailure, why: &str) {
        if let Some(news) = self.failed_again(provider, Some(model), last, why).await {
            self.tell(news);
        }
    }

    /// One more failure in a row of `model` at `provider`, or without one of
    /// the gateway's own key there, whichever model it called: the `last`, and
    /// `why`, in the vendor's words, which are for the log alone. What there is to
    /// tell, if that opens its circuit.
    pub(super) async fn failed_again(&self, provider: &str, model: Option<&str>, last: LastFailure, why: &str) -> Option<News> {
        let name = model.map_or_else(|| key_breaker(provider), |model| model_breaker(provider, model));
        let failures = self.circuit_breaker.record_failure(&name).await?;
        let for_seconds = self.settings().breaker.open_for.as_secs();
        warn!(
            provider = %provider, model = model.unwrap_or("every one, on the gateway's own key"), failures, for_seconds, last_error = %why,
            "a circuit opens: the vendor is left alone for a while"
        );
        Some(News::Failing { provider: provider.to_string(), model: model.map(str::to_string), failures, for_seconds, last })
    }

    /// What is left alone now: a model at a provider, or without one every
    /// model there, for calls on the gateway's own key.
    pub async fn open_circuits(&self) -> Vec<OpenCircuit> {
        let named = |(name, left): (String, Duration)| {
            let (provider, model) = name.split_once('#')?;
            let for_seconds = u64::try_from(left.as_millis()).unwrap_or(u64::MAX).div_ceil(1000);
            Some(OpenCircuit { provider: provider.to_string(), model: (model != GATEWAYS_KEY).then(|| model.to_string()), for_seconds })
        };
        let mut open: Vec<OpenCircuit> = self.circuit_breaker.open().await.into_iter().filter_map(named).collect();
        open.sort_by(|a, b| (&a.provider, &a.model).cmp(&(&b.provider, &b.model)));
        open
    }

    /// A call to `provider` that ran `model` failed with `error`, which counts
    /// against that model there, for everyone, if it says that the vendor is
    /// unwell. What is wrong with a key is `turned_down`'s matter.
    pub(super) async fn record_failed(&self, provider: &str, model: &str, error: &ProviderError) {
        if error.says_the_deployment_is_unhealthy() {
            self.model_failed(provider, model, LastFailure::of(error), &error.words()).await;
        }
    }

    /// The adapters' own refusals of `request`, one for `asked`, as each
    /// deployment it may go to reads it: asked before anything is quoted or
    /// reserved. It is refused only when every one would refuse it, in the
    /// first one's words, since a route sends a refused request on to its next
    /// deployment.
    pub(super) async fn preflight<C: VendorCall>(&self, asked: &ModelSchema, request: &C::Request, plan: &Plan<C::Request>) -> Result<(), ProviderError> {
        let mut refusal = None;
        for deployment in &plan.deployments {
            match self.takes::<C>(asked, request, deployment).await {
                Ok(()) => return Ok(()),
                Err(e) => {
                    refusal.get_or_insert(e);
                }
            }
        }
        refusal.map_or(Ok(()), Err)
    }

    /// Whether `deployment`'s adapter takes `request`, one for `asked`, as its
    /// row reads it, or its refusal. Nothing is sent.
    async fn takes<C: VendorCall>(&self, asked: &ModelSchema, request: &C::Request, deployment: &Deployment<C::Request>) -> Result<(), ProviderError> {
        match &deployment.row {
            None => C::preflight(&self.registry, &deployment.provider, asked, request).await,
            Some(Ok(own)) => C::preflight(&self.registry, &deployment.provider, &own.schema, &own.request).await,
            Some(Err(why)) => Err(ProviderError::InvalidRequest(why.clone())),
        }
    }

    /// What `request`, one for `asked`, costs, the markup included (3D doc
    /// §3G): on the deployment it would go to first if it were sent now, of
    /// those that take it and can serve this caller. One that a fallback
    /// serves costs what the row it runs does. Where all of them are left
    /// alone for now, the first's: what it costs is asked for, not when it
    /// can be made.
    pub(super) async fn quote<C: VendorCall>(
        &self,
        asked: &ModelSchema,
        request: &C::Request,
        plan: &Plan<C::Request>,
        creds: &OrgCredentials,
    ) -> Result<CostEstimate, ProxyError> {
        let mut attempts = Attempts::default();
        let mut quoted = None;
        for place in self.in_order(plan, &asked.id, false) {
            let deployment = &plan.deployments[place];
            let provider = &deployment.provider;
            // As `dispatch` finds them, one after the other.
            if creds.closed_to(provider) {
                attempts.passed_over(provider, not_covered());
                continue;
            }
            let row = match &deployment.row {
                None => asked,
                Some(Ok(own)) => &*own.schema,
                Some(Err(why)) => {
                    attempts.passed_over(provider, Skip::CannotRun(why.clone()));
                    continue;
                }
            };
            if let Err(why) = self.adapter_on::<C>(provider, row, creds.get(provider)).await {
                attempts.passed_over(provider, why);
                continue;
            }
            if let Err(refusal) = self.takes::<C>(asked, request, deployment).await {
                attempts.failed(provider, refusal, None);
                continue;
            }
            if self.let_be(provider, &row.id, creds.get(provider).is_none()).await.is_some() || self.at_its_limit(plan, deployment).await.is_some() {
                quoted = quoted.or(Some(place));
                continue;
            }
            quoted = Some(place);
            break;
        }
        let Some(place) = quoted else { return Err(attempts.into_error(&asked.id)) };
        plan.chosen.store(place, Ordering::SeqCst);
        let breakdown = serde_json::json!({ "model": plan.chosen_row().unwrap_or(asked).id });
        Ok(crate::providers::build_cost_estimate(plan.chosen_usd(), self.cost_markup_percent(), CostSource::Estimated, Some(breakdown)))
    }
}
