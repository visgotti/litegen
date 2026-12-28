use super::*;
use crate::providers::{Failure, Made};

/// Deliver the terminal-generation webhook for `gen`, if its key has one.
///
/// Extracted from the poller because the poller is no longer the only terminal
/// observer: `GET /v1/models3d/{id}` terminalises a 3D row too, and whenever it
/// won the race the row never came up among the poller's active rows again, so
/// the only dispatch site never ran and the caller got no delivery at all.
/// It is sent by the observer whose end was the one written
/// ([`finish_generation`]), which is what makes "at most once" hold.
///
/// It reads the job's key first: a key with no `webhook_url` gets nothing,
/// and its job costs that one read (no outbox claim). Otherwise it hands the
/// delivery to this process's dispatcher
/// ([`deliveries`](crate::proxy::webhook::deliveries)) and returns at once: a
/// webhook endpoint's latency must not stall a poll tick or an HTTP response.
/// It runs within its org's share of the dispatcher.
///
/// The delivery is durable (the webhook outbox, migration 029): the guarded
/// terminal write that came before this call already recorded it in
/// `webhook_outbox`, in the same statement, by a trigger on `generations`.
/// The trigger fires where this is called: a move from `pending` or
/// `processing` to `completed`, `failed` or `cancelled`, of a job whose key
/// has a `webhook_url` then, other than a sync image result (an image with
/// no vendor job id, completed by its own request, which calls no webhook).
/// See the migration's header (029, and 032, which replaced the trigger: a
/// key whose `webhook_url` is `""` has none, and a new delivery is due after
/// its first-attempt grace). Here, after the caller settled the job, this
/// replica claims that delivery and sends its first attempt at once
/// ([`Outbox::send_first`]); a retry, or a delivery a replica recorded and
/// never sent (it died), goes out from the outbox's dispatcher on any
/// replica once due, and a stop leaves it due rather than waiting for it. Where none was recorded (a store that keeps no outbox, or
/// a database restored without the trigger, which then warns) the webhook
/// goes out from memory, as before 029: its retries wait in this process,
/// and a graceful stop waits for them within the grace.
///
/// [`Outbox::send_first`]: crate::proxy::webhook::Outbox::send_first
pub(crate) async fn dispatch_terminal_webhook(
    db: &Arc<dyn DatabaseStore>,
    wh_client: &reqwest::Client,
    mode: crate::config::Mode,
    gen: crate::types::Generation,
    presenting: Option<crate::access::present::Presenting>,
) {
    let Some(key_id) = gen.key_id else { return };
    // Only a key with a webhook gets one: the terminal moment of every other
    // key's job costs this one read, and no outbox claim (review 2026-11-15
    // round 2, finding 7).
    let key = match db.get_api_key(&key_id).await {
        Ok(Some(key)) if key.webhook_url.as_deref().is_some_and(|u| !u.is_empty()) => key,
        Ok(Some(_)) => return,
        Ok(None) => {
            warn!(generation_id = %gen.id, key_id = %key_id, "key not found for webhook");
            return;
        }
        Err(e) => {
            warn!(generation_id = %gen.id, error = %e, "failed to lookup key for webhook; a delivery its terminal write recorded is sent once its grace is over");
            return;
        }
    };
    // Who may reach the deployment's network: the deployment's setting, or
    // its default when there is no state to read it from.
    let internal = presenting.as_ref().map(|p| p.router.config.webhooks.internal_targets).unwrap_or_default();
    let db2 = db.clone();
    let wh_client = wh_client.clone();
    let gen_id = gen.id.clone();
    let org = gen.org_id.clone().unwrap_or_else(|| crate::api::middleware::DEFAULT_ORG_ID.to_string());
    let delivery_of = gen.id.clone();
    // It waits for its turn, and what was asked for is read again by then.
    let gen = gen.while_it_is_asked_about();

    crate::proxy::webhook::deliveries().spawn(&org, &delivery_of, async move {
        // The outbox's delivery, which the terminal write recorded: its first
        // attempt goes out now, from this task. Only where none was recorded
        // does the webhook go out from memory, below.
        let mut unrecorded = false;
        if db2.keeps_webhook_outbox() {
            let sending = crate::proxy::webhook::SendContext::new(mode, presenting.clone(), wh_client.clone());
            match crate::proxy::webhook::outbox().send_first(&db2, &sending, &gen_id).await {
                crate::proxy::webhook::FirstAttempt::Unrecorded => unrecorded = true,
                crate::proxy::webhook::FirstAttempt::Sent | crate::proxy::webhook::FirstAttempt::LeftToTheOutbox => return,
            }
        }
        // The payload is the row as its terminal write and settlement left it,
        // re-read: the caller's `metadata` and every other part of the row are
        // what `GET /v1/generations/{id}` answers, and a refunded job reads
        // `cost_usd: 0`. The observer's own copy stands in if the read fails.
        let mut gen = match db2.get_generation(&gen_id).await {
            Ok(Some(row)) if row.status.is_terminal() => row,
            _ => gen,
        };
        // The key's own webhook gets the files as that key may open them:
        // signed links in a `signed` app, the file route in a `private` one.
        if let Some(presenting) = presenting {
            use crate::access::present::{FileOwner, Viewer};
            presenting.presenter(&FileOwner::of(&gen), Viewer::Owner).await.present_row(&mut gen).await;
        }
        if unrecorded {
            warn!(
                generation_id = %gen_id,
                "no outbox delivery was recorded for a terminal webhook (the database lacks migration 029's trigger \
                 webhook_outbox_on_terminal); sending it from memory, as before 029, where a crash or a stop loses it"
            );
        }
        let url = key.webhook_url.clone().unwrap_or_default();
        // SSRF re-validation: re-check the URL at dispatch time, for the
        // key's owner now, so a key whose webhook_url predates the
        // create/patch validation, a demoted or departed owner's key, or a
        // host that now resolves to an internal address can't be used as an
        // SSRF vector. Only a key of the deployment's may reach its network
        // (SEC-STWEBHOOK); every other key goes out on a public-only client.
        let inside = crate::proxy::webhook::may_reach_inside(&*db2, mode, internal, key.owner_user_id.as_deref()).await.unwrap_or_else(|e| {
            warn!(generation_id = %gen_id, error = %e, "could not look up a webhook key's owner; holding it to public addresses");
            false
        });
        let wh_client = if inside {
            wh_client
        } else {
            if let Err(reason) = crate::util::ssrf::validate_public_url(&url).await {
                warn!(generation_id = %gen_id, reason = %reason, "skipping webhook dispatch: disallowed url");
                return;
            }
            crate::util::ssrf::public_only_client()
        };
        let secret = key.key_hash.clone();
        let key_id_str = key_id.to_string();
        // SSRF hardening: dispatch with the no-redirect client so a public
        // webhook host can't 3xx-redirect the POST into an internal target.
        if let Err(e) = dispatch_webhook_logged(&wh_client, &url, Some(&secret), &gen, db2, &key_id_str).await {
            warn!(generation_id = %gen_id, error = %e, "webhook dispatch failed");
        }
    });
}

/// A job's end, as the observer that saw it tells [`finish_generation`].
pub(crate) struct Ending {
    /// `completed`, `failed` or `cancelled`.
    pub status: GenerationStatus,
    /// `None` leaves the row's.
    pub progress: Option<i32>,
    pub result_url: Option<String>,
    /// Why it has no result, and whose word that is.
    pub failure: Option<Failure>,
    /// Merged into the row's metadata: the assets its delivery kept.
    pub metadata: Option<serde_json::Value>,
    /// What this observer put in a store for the job, `metadata`'s assets
    /// among it: each is recorded with its place there.
    pub stored: Option<Stored>,
    /// This observer's claim on the job's delivery, held until the end is written.
    pub claim: Option<crate::proxy::delivery_lease::DeliveryClaim>,
    /// Leave a job that another observer is delivering to it: for an end that
    /// didn't see the job end at its vendor (a cancel, a reap).
    pub yields: bool,
}

impl Ending {
    /// A job that ends `status` with nothing delivered.
    pub(crate) fn without_result(status: GenerationStatus, failure: Option<Failure>) -> Self {
        Self { status, progress: None, result_url: None, failure, metadata: None, stored: None, claim: None, yields: false }
    }
}

/// The files an observer put in `store` for a job, by the URLs it gave them.
pub(crate) struct Stored {
    pub store: Arc<dyn crate::proxy::storage::ImageStorage>,
    pub urls: Vec<String>,
}

/// End `job`: the one way a job ends, whoever sees it (the poller, a reap, a
/// client's `GET /v1/videos/{id}` or `GET /v1/models3d/{id}`, a cancel).
///
/// - Its row, its request log's and its refund are one transaction
///   ([`DatabaseStore::end_job`]): of the observers that see it end, exactly one
///   ends it, and an error leaves it in flight for the next. One that may
///   have been written all the same is asked for again: the row then says.
/// - The observer that ended it sends its webhook, which that transaction
///   recorded.
/// - Each asset it kept is recorded with where it is ([`record_places`]).
/// - The files this observer stored for a job that didn't end `completed` are
///   deleted: no row names them, so neither a delete nor a retention would.
///
/// It runs to its end on a task of its own, which a stop waits for: the client
/// whose request saw the job end may have hung up.
///
/// [`record_places`]: crate::store::record_places
pub(crate) async fn finish_generation(
    db: &Arc<dyn DatabaseStore>,
    notify: &Notify<'_>,
    job: &crate::types::Generation,
    ending: Ending,
) -> Result<crate::db::JobEnded, sqlx::Error> {
    use crate::db::JobEnded;
    let (db, wh_client, mode, presenting) = (db.clone(), notify.wh_client.clone(), notify.mode, notify.presenting.cloned());
    let (id, org_id, app_id, cost_usd) = (job.id.clone(), job.org_id.clone(), job.app_id.clone(), job.cost_usd);
    let finished = crate::shutdown::spawn_tracked(async move {
        let Ending { status, progress, result_url, failure, mut metadata, stored, claim, yields } = ending;
        if let (Some(metadata), Some(stored)) = (metadata.as_mut(), stored.as_ref()) {
            crate::store::record_places(metadata, &*stored.store);
        }
        let end = crate::db::JobEnd {
            status,
            progress,
            result_url: result_url.as_deref(),
            failure: failure.as_ref(),
            metadata: metadata.as_ref(),
            yields_to: yields.then(|| crate::proxy::delivery_lease::delivery_of_another(claim.as_ref())),
        };
        let made = end.made();
        let ended = match db.end_job(&id, &end).await {
            Err(e) if crate::db::may_have_landed(&e) => match db.end_job(&id, &end).await? {
                // Ended so by the try whose answer was lost. What comes after an end is owed all the same.
                JobEnded::Before(row) if row.status == status => {
                    let refunded_usd = if row.status == GenerationStatus::Completed { 0.0 } else { cost_usd };
                    JobEnded::Here { row, refunded_usd }
                }
                ended => ended,
            },
            ended => ended?,
        };
        // The end is written, or another observer's is: the next one that asks
        // for the delivery finds it done.
        drop(claim);
        let completed = match &ended {
            JobEnded::Here { row, refunded_usd } => {
                info!(generation_id = %id, status = %row.status, refunded_usd, "a generation ended");
                crate::measures::generation(crate::measures::Ended {
                    media: &row.media_type,
                    provider: &row.provider,
                    model: &row.model,
                    status: &row.status.to_string(),
                    took: (chrono::Utc::now() - row.created_at).to_std().unwrap_or_default(),
                    charged_usd: row.cost_usd,
                });
                // Of a cancelled one its vendor is asked first.
                if row.status == GenerationStatus::Failed && made == Made::Maybe {
                    crate::management::enforce::say_undelivered_job(&id, row.metadata.as_ref(), *refunded_usd);
                }
                dispatch_terminal_webhook(&db, &wh_client, mode, (**row).clone(), presenting).await;
                row.status == GenerationStatus::Completed
            }
            // The observer that completed it stored its files at the same keys.
            JobEnded::Before(row) => row.status == GenerationStatus::Completed,
            JobEnded::Busy => true,
            JobEnded::Missing => {
                crate::proxy::tenant_files::record_files_of_a_vanished_generation(
                    &*db,
                    &id,
                    org_id.as_deref(),
                    app_id.as_deref(),
                    result_url.as_deref(),
                    metadata.as_ref(),
                )
                .await;
                true
            }
        };
        if let Some(stored) = stored.filter(|_| !completed) {
            crate::proxy::tenant_files::delete_unnamed(&*db, stored.store, app_id.as_deref(), &id, &stored.urls).await;
        }
        Ok(ended)
    });
    finished.await.unwrap_or_else(|e| Err(sqlx::Error::Protocol(format!("ending a generation stopped: {e}"))))
}
