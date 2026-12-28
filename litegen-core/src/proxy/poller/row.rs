use super::*;
use crate::providers::{Failure, ImageJobPoll, KeyTrouble, ProviderCredentials, ProviderError};
use crate::proxy::delivery_lease::{claim_file_delivery, in_time, Delivery, DeliveryClaim};
use crate::proxy::router::ClaimedPoll;

/// End a stuck generation `failed`, with its `failure`, so it leaves the active
/// window: refunded, and its webhook sent, as for any other end. `claim` is
/// this poll's own claim on its delivery, if it has one; a job another observer
/// is delivering is left to that one.
pub(super) async fn reap_generation(db: &Arc<dyn DatabaseStore>, gen: &Generation, failure: Failure, notify: &Notify<'_>, claim: Option<DeliveryClaim>) {
    use crate::db::JobEnded;
    let ending = Ending { progress: Some(0), claim, yields: true, ..Ending::without_result(GenerationStatus::Failed, Some(failure)) };
    match finish_generation(db, notify, gen, ending).await {
        Ok(JobEnded::Here { .. }) => forget_router_job(notify.presenting, &gen.id).await,
        Ok(JobEnded::Busy) => info!(generation_id = %gen.id, "poller: another observer is delivering this generation; leaving its end to it"),
        Ok(_) => info!(generation_id = %gen.id, "poller: not reaping an already-terminal generation"),
        // Still active, so a later round reaps it again.
        Err(e) => warn!(generation_id = %gen.id, error = %e, "poller: failed to reap stuck generation"),
    }
}

/// What a row's poll came to, for this replica's claim on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Polled {
    /// Its vendor was asked, or its job has ended: the claim stays, and this
    /// replica's next round asks again.
    Asked,
    /// Its job has finished, but this replica can't deliver it now: no slot
    /// came free, or another observer is at it. Any replica may ask next.
    StoodAside,
    /// This replica can't ask about it. Another may be able to: during an
    /// upgrade one has a model or a provider that another hasn't, and a key
    /// may be set, or readable, on one alone.
    NotMine,
}

/// What a vendor's answer means for the row, normalised across modalities so
/// the reaper, the DB update and the webhook dispatch stay modality-agnostic.
/// A completed video or 3D row always carries `assets`: the clip
/// `rehost_video` kept, or every mesh.
struct Outcome {
    status: GenerationStatus,
    progress: u8,
    result_url: Option<String>,
    error: Option<Failure>,
    /// The kept files, as they go into the row's metadata.
    assets: Option<serde_json::Value>,
    /// The files this poll stored, and where: deleted again when the job turns
    /// out to have ended without them.
    stored: Option<Stored>,
    /// This poll's claim on the job's delivery, held until the outcome is
    /// written.
    claim: Option<DeliveryClaim>,
    /// The job has finished and its delivery is left for later
    /// ([`Polled::StoodAside`]).
    stood_aside: bool,
}

impl Outcome {
    /// A status with nothing delivered.
    fn plain(status: GenerationStatus, progress: u8, error: Option<Failure>) -> Self {
        Self { status, progress, result_url: None, error, assets: None, stored: None, claim: None, stood_aside: false }
    }
}

/// One row's poll: what its vendor says of the job, and what that means for
/// the row. A finished job is delivered here, and a job that ended ended.
pub(super) async fn poll_row(poller: &Poller, gen: &Generation, age: Age, asking: &Asking) -> Polled {
    let row = RowPoll { poller, gen, age, asking };
    row.run().await.unwrap_or_else(|decided| decided)
}

/// A row being polled. Its steps end the poll early with what it came to, as
/// an `Err`.
struct RowPoll<'a> {
    poller: &'a Poller,
    gen: &'a Generation,
    age: Age,
    asking: &'a Asking,
}

impl RowPoll<'_> {
    async fn run(&self) -> Result<Polled, Polled> {
        let gen = self.gen;
        // A row this new and without its vendor account may still be waiting
        // for it (ACCOUNT_RECORD_GRACE_SECS). Read as a row from before litegen
        // recorded one, it would be polled on a guessed key. One of no org can
        // only run on the gateway's key, and is polled at once. So is every one
        // without a secrets key here, since nobody stores a key on such a
        // gateway: where an org's is stored all the same, none is guessed
        // (`resolve_job_credential`). (The database gives a row with no org the
        // default org, so the secrets key is what usually decides.)
        if self.age.just_made() && gen.org_id.is_some() && self.poller.secrets_key.is_some() && recorded_vendor_account(gen).is_none() {
            info!(generation_id = %gen.id, "poller: a new generation's vendor account isn't recorded yet, skipping it this round");
            return Err(Polled::Asked);
        }
        let creds = self.credentials().await?;
        let outcome = match gen.media_type.as_str() {
            "video" => self.video(creds).await?,
            "model3d" => self.model3d(creds).await?,
            // A late image (docs/async-images.md): a job the vendor took after
            // the call that submitted it had answered.
            "image" => self.image(creds).await?,
            // Nothing else is async: a row of any other kind that is still
            // active here lost its write.
            _ => return Err(self.wait("no async provider drives this generation", None).await),
        };
        Ok(self.settle(outcome).await)
    }

    // ─── Ends that need no answer ───────────────────────────────────────

    /// Nothing more can be done about the row now. It is asked about again,
    /// and past the maximum age it is failed, saying `why`.
    async fn wait(&self, why: &str, claim: Option<DeliveryClaim>) -> Polled {
        self.wait_logging(why, why, claim).await
    }

    /// [`wait`](Self::wait), with a `reason` for the log that whoever can read
    /// the row isn't told.
    async fn wait_logging(&self, why: &str, reason: &str, claim: Option<DeliveryClaim>) -> Polled {
        let gen = self.gen;
        if self.age.over() {
            warn!(generation_id = %gen.id, provider = %gen.provider, reason = %reason, "poller: past the maximum age, reaping");
            reap_generation(&self.poller.db, gen, why.into(), &self.poller.notify(), claim).await;
        } else {
            let polls = self.poller.rows().say_it_waits(&gen.id, why);
            if let Some(polls) = polls {
                warn!(generation_id = %gen.id, provider = %gen.provider, reason = %reason, polls, "poller: nothing came of this poll, will retry");
            }
        }
        Polled::Asked
    }

    /// This replica can't ask about the job, saying `why`: it is left to the
    /// others, and past the maximum age it is failed, when none of them could.
    async fn not_mine(&self, why: &str) -> Polled {
        if self.age.over() {
            return self.wait(why, None).await;
        }
        warn!(generation_id = %self.gen.id, provider = %self.gen.provider, reason = %why, "poller: this replica can't ask about this generation; leaving it to another");
        Polled::NotMine
    }

    /// A poll that failed. What the adapter says of this replica (it has no
    /// such model, or no key) is not the vendor's word on the job. Nor is its
    /// refusal of the key: the job goes on, and is there to be had once the key
    /// is replaced or the account is paid. Any other error that can't pass ends
    /// the job (it is gone, and asking again can't recover it), and one that can
    /// waits for the next poll.
    async fn failed(&self, e: ProviderError, claim: Option<DeliveryClaim>) -> Polled {
        let provider = &self.gen.provider;
        let refused = KeyTrouble::of(provider, &e).map(|trouble| if trouble.passes() { "takes no more requests for now" } else { "can't be used now" });
        match (&e, refused) {
            (ProviderError::ModelNotSupported { .. } | ProviderError::NotConfigured(_), _) => self.not_mine(&e.to_string()).await,
            (_, Some(refused)) => {
                let account = format!("the account at {provider} that it runs on");
                // What the vendor says of the gateway's own is for its operator.
                let tenants_own = recorded_vendor_account(self.gen).is_some_and(|account| account != "platform");
                let why = if tenants_own { format!("{account}, by the key saved under Providers, {refused}: {e}") } else { format!("{account} {refused}") };
                self.wait_logging(&why, &format!("{account} {refused}: {e}"), claim).await
            }
            _ if e.is_retryable() => self.wait(&format!("timed out awaiting provider: {e}"), claim).await,
            _ => {
                warn!(generation_id = %self.gen.id, error = %e, "poller: non-retryable poll error, marking failed");
                let failure = Failure::new(e.to_string(), e.made(true));
                reap_generation(&self.poller.db, self.gen, failure, &self.poller.notify(), claim).await;
                Polled::Asked
            }
        }
    }

    // ─── What asking the vendor needs ───────────────────────────────────

    /// The key of the vendor account this job ran on
    /// (`resolve_job_credential`): `None` is the gateway's own instance. With
    /// no key of that account to use now, the job is not asked about on
    /// another account's, which would answer 404 and fail a job the vendor
    /// ran: this replica leaves it, and past the maximum age it is reaped with
    /// the reason.
    ///
    /// Left again and again, such a row warns the first time and at the first
    /// poll past each SKIP_WARNING_EVERY_SECS mark of its age, with what
    /// failed, and logs at debug between them; its reap always warns. The row
    /// records the mark it warned at, so each mark warns once whichever
    /// replica polls.
    async fn credentials(&self) -> Result<Option<ProviderCredentials>, Polled> {
        let (gen, db, secrets_key) = (self.gen, &self.poller.db, self.poller.secrets_key);
        let mut loud = self.age.over();
        let mut resolved = resolve_job_credential_logging(db, secrets_key, gen, loud).await;
        // A database that can't record the mark warns: never a skip unsaid.
        if !loud && matches!(resolved, JobCredential::Unavailable(_)) && db.note_poll_skip_warning(&gen.id, self.age.skip_mark()).await.unwrap_or(true) {
            // This poll warns: the key is asked for again, out loud, so the
            // warning says what failed (a lookup, a decrypt, a parse).
            loud = true;
            resolved = resolve_job_credential_logging(db, secrets_key, gen, loud).await;
        }
        let why = match resolved.into_request_credentials() {
            Ok(creds) => return Ok(creds),
            Err(why) => why,
        };
        if self.age.over() {
            return Err(self.wait(&why, None).await);
        }
        if loud {
            warn!(generation_id = %gen.id, provider = %gen.provider, reason = %why, "poller: no key of the account this job ran on, leaving it until there is one (this warns the first time and at each 10 minutes of the job's age)");
        } else {
            tracing::debug!(generation_id = %gen.id, provider = %gen.provider, reason = %why, "poller: no key of the account this job ran on, leaving it");
        }
        Err(Polled::NotMine)
    }

    /// The vendor's id of the job. A row without one lost the write that named
    /// it, and nobody can ask about it.
    async fn vendor_job(&self) -> Result<String, Polled> {
        match self.gen.provider_job_id.clone() {
            Some(job) => Ok(job),
            None => Err(self.wait("no provider job id was recorded", None).await),
        }
    }

    /// `found`, this replica's adapter for the row's provider.
    async fn adapter<P>(&self, found: Option<P>) -> Result<P, Polled> {
        match found {
            Some(adapter) => Ok(adapter),
            None => Err(self.not_mine("provider no longer configured").await),
        }
    }

    fn delivery(&self) -> Delivery<'_> {
        Delivery { db: &self.poller.db, id: &self.gen.id, org_id: self.gen.org_id.as_deref() }
    }

    /// Where the job's files go: its app's own bucket and prefix, or `ours` in
    /// litegen's store. An app's bucket that is down is an error where
    /// litegen's store may not stand in for it.
    async fn store(&self, ours: (Arc<dyn ImageStorage>, Option<String>)) -> Result<(Arc<dyn ImageStorage>, Option<String>), String> {
        let Poller { db, secrets_key, mode, presenting, .. } = self.poller;
        let Some(app_id) = self.gen.app_id.as_deref() else { return Ok(ours) };
        let default_aws = crate::config::AwsConfig::default();
        let aws = presenting.as_ref().map_or(&default_aws, |p| &p.router.config.aws);
        // Whose this deployment's app buckets are: by the poller's mode, with
        // the tests' switch read from the router's config when there is one.
        let tenant = crate::api::handlers::tenant_bucket(*mode, presenting.as_ref().map(|p| p.router.config.as_ref()));
        let own = crate::api::handlers::app_store_for_writing(db, *secrets_key, aws, tenant, app_id).await?;
        Ok(own.unwrap_or(ours))
    }

    // ─── Each kind of job ───────────────────────────────────────────────

    async fn video(&self, creds: Option<ProviderCredentials>) -> Result<Outcome, Polled> {
        let (poller, gen) = (self.poller, self.gen);
        let provider = self.adapter(poller.registry.video_provider_for_job(&gen.provider, creds).await).await?;
        let handle = crate::providers::VideoGenerationHandle {
            provider_job_id: self.vendor_job().await?,
            provider: gen.provider.clone(),
            model: gen.vendor_model().to_string(),
        };
        // Kept or not as the request decided at submit. A finished video that
        // is kept is claimed before any of it is downloaded: one observer
        // keeps it, and the others stand aside.
        let keep = crate::access::row_keeps_outputs(gen.metadata.as_ref());
        let asked = crate::proxy::router::poll_video_claimed(&provider, &handle, keep, self.delivery(), poller.observer, self.asking).await;
        let ClaimedPoll { mut poll, claim, stood_aside } = match asked {
            Ok(asked) => asked,
            Err((e, claim)) => return Err(self.failed(e, claim).await),
        };
        if poll.status != GenerationStatus::Completed {
            return Ok(Outcome { result_url: poll.video_url, claim, stood_aside, ..Outcome::plain(poll.status, poll.progress, poll.error) });
        }
        // Keep it now, in the poll that saw it finish: the vendor's URL may
        // expire within the hour.
        let ours = (poller.model3d_store.clone(), None);
        let kept_where = if keep { self.store(ours).await } else { Ok(ours) };
        let (store, prefix) = match kept_where {
            Ok(found) => found,
            Err(why) => return Err(self.wait(&format!("the video finished but could not be kept: {why}"), claim).await),
        };
        // The clip moves on, wherever its adapter put it.
        let data = poll.video_data.take();
        let public_only = !poller.presenting.as_ref().is_some_and(|p| p.router.config.storage_access.unchecked_vendor_hosts);
        let names = poller.file_names(&gen.id, crate::store::VIDEO_PATH_PREFIX, prefix.as_deref());
        let keeping = crate::proxy::router::rehost_video(&store, &names, data, poll.video_url.as_deref(), poll.content_type.as_deref(), keep, public_only);
        let kept = in_time(claim.as_ref(), keeping).await.unwrap_or_else(|late| Err(late.into()));
        match kept {
            Ok(kept) => Ok(Outcome {
                assets: Some(serde_json::json!({ "assets": [kept.asset] })),
                stored: keep.then(|| Stored { store, urls: vec![kept.url.clone()] }),
                result_url: Some(kept.url),
                claim,
                ..Outcome::plain(poll.status, poll.progress, poll.error)
            }),
            // Nothing litegen can keep: the generation has failed, and it ends
            // now as any vendor failure does (refund, webhook).
            Err(crate::proxy::router::RehostError::Permanent(why)) => Ok(Outcome {
                claim,
                ..Outcome::plain(GenerationStatus::Failed, poll.progress, Some(format!("the video finished but could not be kept: {why}").into()))
            }),
            Err(passing) => Err(self.wait(&format!("the video finished but could not be kept: {passing}"), claim).await),
        }
    }

    async fn model3d(&self, creds: Option<ProviderCredentials>) -> Result<Outcome, Polled> {
        let (poller, gen) = (self.poller, self.gen);
        let provider = self.adapter(poller.registry.model3d_provider_for_job(&gen.provider, creds).await).await?;
        let handle = crate::providers::Model3dGenerationHandle {
            provider_job_id: self.vendor_job().await?,
            provider: gen.provider.clone(),
            model: gen.vendor_model().to_string(),
            stage_context: gen.metadata.as_ref().and_then(|m| m.get("stage_context").cloned()),
        };
        // What the delivery must do, read off the row: the poller cannot see
        // the router's job map.
        let plan = crate::proxy::model3d_deliver::DeliveryPlan::from_row(gen);
        let asked = crate::proxy::router::poll_model3d_claimed(&provider, &handle, plan.keep_nothing, self.delivery(), poller.observer, self.asking).await;
        let ClaimedPoll { mut poll, claim, stood_aside } = match asked {
            Ok(asked) => asked,
            Err((e, claim)) => return Err(self.failed(e, claim).await),
        };
        if poll.status != GenerationStatus::Completed {
            return Ok(Outcome { claim, stood_aside, ..Outcome::plain(poll.status, poll.progress, poll.error) });
        }
        // Normalise, measure and fill in the promised containers BEFORE they
        // are stored: the step the client's poll runs too, by the plan read
        // off the row above. The server's `mesh.draco` settings come from the
        // router's config, as the client's poll reads them.
        let requested = plan.requested_formats.clone();
        let keep = !plan.keep_nothing;
        let draco = poller.presenting.as_ref().map_or_else(|| crate::config::DracoConfig::default().options(), |p| p.router.config.mesh.draco.options());
        if let Err(late) =
            in_time(claim.as_ref(), crate::proxy::model3d_deliver::deliver_poll(&mut poll, plan, &gen.id, draco, claim.as_ref().map(DeliveryClaim::hold))).await
        {
            return Err(self.wait(&format!("the 3d assets could not be delivered: {late}"), claim).await);
        }
        // A job without its mesh, or without a container it was promised, has
        // failed there: a paid generation the caller can't use, which ends as
        // any failure does (its refund, its webhook).
        if poll.status != GenerationStatus::Completed {
            return Ok(Outcome { claim, ..Outcome::plain(poll.status, poll.progress, poll.error) });
        }
        let (assets, stored) = if keep {
            // Stored now, in the poll that observed completion: several
            // vendors expire their download URLs within minutes.
            let (store, prefix) = match self.store((poller.model3d_store.clone(), None)).await {
                Ok(found) => found,
                Err(why) => return Err(self.wait(&format!("could not store the 3d assets: {why}"), claim).await),
            };
            // The files move on to the store, never copied. A store that fails
            // is tried again at a later poll, up to the maximum age: a job is
            // never reported completed with no mesh.
            let names = poller.file_names(&gen.id, crate::store::MODEL3D_PATH_PREFIX, prefix.as_deref());
            let storing = crate::proxy::router::rehost_model3d_files(&store, &names, std::mem::take(&mut poll.files));
            let assets = match in_time(claim.as_ref(), storing).await {
                Ok(Ok(kept)) => kept,
                Ok(Err(e)) => return Err(self.wait(&format!("could not store the 3d assets: {e}"), claim).await),
                Err(late) => return Err(self.wait(&format!("could not store the 3d assets: {late}"), claim).await),
            };
            let stored = Stored { store, urls: assets.iter().map(|a| a.url.clone()).collect() };
            (assets, Some(stored))
        } else {
            // Keeping nothing: the vendor's own files are the answer, or there is none.
            match crate::proxy::router::keep_nothing_model3d_assets(&poll.files) {
                Ok(handed_out) => (handed_out, None),
                Err(why) => return Ok(Outcome { claim, ..Outcome::plain(GenerationStatus::Failed, poll.progress, Some(why.into())) }),
            }
        };
        // GLB first, as `Model3dGenerationResponse::mesh()` picks it: with
        // several containers delivered, `result_url` must not depend on which
        // one the adapter happened to push first.
        let meshes = || assets.iter().filter(|a| a.kind == crate::types::Model3dAssetKind::Mesh);
        let mesh = meshes().find(|a| a.format.eq_ignore_ascii_case(crate::types::DEFAULT_MODEL3D_FORMAT)).or_else(|| meshes().next()).map(|a| a.url.clone());
        Ok(Outcome {
            result_url: mesh,
            // The terminal write merges into the row's metadata, so what the
            // submit put there stays; `requested_formats` is re-stated for a
            // row whose submit's record of them was lost.
            assets: Some(serde_json::json!({ "assets": assets, "requested_formats": requested })),
            stored,
            claim,
            ..Outcome::plain(poll.status, poll.progress, poll.error)
        })
    }

    async fn image(&self, creds: Option<ProviderCredentials>) -> Result<Outcome, Polled> {
        let (poller, gen) = (self.poller, self.gen);
        let provider = self.adapter(poller.registry.image_provider_for_job(&gen.provider, creds).await).await?;
        let job = self.vendor_job().await?;
        let resume = gen.metadata.as_ref().and_then(|m| m.pointer("/image_job/resume")).filter(|v| !v.is_null());
        // The vendor hands the image over in the same call. It has the answer
        // budget to say whether the image is done; the image's download, once
        // it starts, isn't counted.
        let output = match AnswerBudget::whole(self.asking).answer(provider.poll_job(gen.vendor_model(), &job, resume)).await {
            Ok(ImageJobPoll::Running) => return Ok(Outcome::plain(GenerationStatus::Processing, 50, None)),
            Ok(ImageJobPoll::Failed(failure)) => return Ok(Outcome::plain(GenerationStatus::Failed, 0, Some(failure))),
            Ok(ImageJobPoll::Done(output)) => output,
            Err(e) => return Err(self.failed(e, None).await),
        };
        // As a video is: a cancel from here on is told the job is finishing.
        // It keeps its turn while it waits for a slot, since its bytes are in
        // hand: the turns bound how many images wait so.
        let Some(claim) = claim_file_delivery(self.delivery(), poller.observer).await else {
            return Ok(Outcome { stood_aside: true, ..Outcome::plain(GenerationStatus::Processing, 99, None) });
        };
        self.asking.answered();
        let keeping = async {
            let ours = poller.presenting.as_ref().map_or_else(|| (poller.model3d_store.clone(), None), |p| p.router.image_home());
            let (store, prefix) = self.store(ours).await?;
            let names = poller.file_names(&gen.id, crate::store::IMAGE_PATH_PREFIX, prefix.as_deref());
            let assets = keep_late_image(&store, &names, output).await?;
            Ok::<_, String>((assets, store))
        };
        let kept = in_time(Some(&claim), keeping).await.unwrap_or_else(|late| Err(late.to_string()));
        match kept {
            Ok((assets, store)) => Ok(Outcome {
                result_url: assets.first().map(|a| a.url.clone()),
                assets: Some(serde_json::json!({ "assets": assets })),
                stored: Some(Stored { store, urls: assets.iter().map(|a| a.url.clone()).collect() }),
                claim: Some(claim),
                ..Outcome::plain(GenerationStatus::Completed, 100, None)
            }),
            Err(why) => Err(self.wait(&format!("the image finished but could not be kept: {why}"), Some(claim)).await),
        }
    }

    // ─── What the answer means for the row ──────────────────────────────

    async fn settle(&self, outcome: Outcome) -> Polled {
        let (db, gen) = (&self.poller.db, self.gen);
        if outcome.status.is_terminal() {
            let ending = Ending {
                status: outcome.status,
                progress: Some(outcome.progress as i32),
                result_url: outcome.result_url,
                failure: outcome.error,
                metadata: outcome.assets,
                stored: outcome.stored,
                claim: outcome.claim,
                yields: false,
            };
            match finish_generation(db, &self.poller.notify(), gen, ending).await {
                Ok(crate::db::JobEnded::Here { .. }) => forget_router_job(self.poller.presenting.as_ref(), &gen.id).await,
                Ok(_) => info!(generation_id = %gen.id, "poller: row already terminal, leaving it to the observer that wrote it"),
                Err(e) => warn!(generation_id = %gen.id, error = %e, "poller: could not end a generation; the next poll sees it end again"),
            }
            return Polled::Asked;
        }
        // A row whose vendor still runs its job past the maximum age is stuck.
        // One that only had to stand aside isn't: its vendor made the job, and
        // a later poll delivers it.
        if self.age.over() && !outcome.stood_aside {
            return self.wait("timed out: no terminal status within max active age", outcome.claim).await;
        }
        // Still running. Only while the row is in flight: a cancel or a client's
        // poll may have ended it since this round read it.
        let status = outcome.status.to_string();
        match db
            .update_generation_if_active(&gen.id, &status, outcome.progress as i32, outcome.result_url.as_deref(), outcome.error.as_deref(), None, None)
            .await
        {
            Ok(_) => info!(generation_id = %gen.id, status = %status, progress = %outcome.progress, "poller: updated generation status"),
            Err(e) => warn!(generation_id = %gen.id, error = %e, "poller: update_generation_if_active failed"),
        }
        if outcome.stood_aside {
            info!(generation_id = %gen.id, "poller: this finished generation is delivered elsewhere, or once a slot is free");
            return Polled::StoodAside;
        }
        Polled::Asked
    }
}

/// The job has ended, by this replica's own terminal write: if this replica's
/// router took its submit, the router lets it go now. A client's poll then
/// answers from the row, as on any other replica, and the map holds no job
/// (and no provider instance) that has ended. The router also lets any job go
/// past its maximum age.
async fn forget_router_job(presenting: Option<&Presenting>, id: &str) {
    if let Some(presenting) = presenting {
        presenting.router.forget_video_job(id).await;
        presenting.router.forget_model3d_job(id).await;
    }
}

/// A late image's files, kept as the call would have kept them.
pub(super) async fn keep_late_image(
    store: &Arc<dyn ImageStorage>,
    names: &crate::store::FileNames,
    mut output: crate::providers::GenerationOutput,
) -> Result<Vec<crate::types::GenerationAsset>, String> {
    let more = std::mem::take(&mut output.more);
    let mut assets = Vec::with_capacity(1 + more.len());
    for (i, image) in std::iter::once(output).chain(more).enumerate() {
        let content_type = image.image_type();
        let kept = crate::store::keep_image(&**store, names, i, &bytes::Bytes::from(image.data), &content_type).await;
        assets.push(kept.map_err(|e| format!("storing image {i}: {e}"))?);
    }
    Ok(assets)
}
