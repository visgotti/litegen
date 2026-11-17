use super::*;

/// Deliver the terminal-generation webhook for `gen`, if its key has one.
///
/// Extracted from the poller because the poller is no longer the only terminal
/// observer: `GET /v1/models3d/{id}` terminalises a 3D row too, and whenever it
/// won the race the row never came up among the poller's active rows again, so
/// the only dispatch site never ran and the caller got no delivery at all.
/// Both callers dispatch only when their guarded UPDATE actually wrote the row,
/// which is what makes "at most once" hold.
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

/// Settle a generation's terminal transition, by the observer whose guarded
/// write decided it: its request log takes the outcome, and a job that ended
/// `failed` or `cancelled` gives back what it was billed (L18). Returns the
/// amount refunded.
///
/// Every terminal path calls this — the poller, a reap, `GET /v1/videos/{id}`,
/// `GET /v1/models3d/{id}` and a cancel — and only after winning the write, so
/// a generation is settled once; the refund's own claim keeps it once even so.
pub(crate) async fn settle_terminal(db: &Arc<dyn DatabaseStore>, id: &str, status: &str, error: Option<&str>) -> f64 {
    if let Err(e) = db.update_request_log_status(id, status, error).await {
        warn!(generation_id = %id, error = %e, "failed to settle the request log");
    }
    if status != "failed" && status != "cancelled" {
        return 0.0;
    }
    refund_generation(db, id).await
}

/// Give back what a failed or cancelled generation was billed: to its key's
/// quota, and to every principal's limits it was charged against (recorded
/// on the row at submit as `billing.limits`). The row's cost and its log's
/// go to 0, so `usage`, `/v1/logs` and `/v1/stats` read what was kept.
async fn refund_generation(db: &Arc<dyn DatabaseStore>, id: &str) -> f64 {
    let gen = match db.get_generation(id).await {
        Ok(Some(gen)) if gen.cost_usd > 0.0 => gen,
        Ok(_) => return 0.0,
        Err(e) => {
            warn!(generation_id = %id, error = %e, "refund: could not read the generation");
            return 0.0;
        }
    };
    match db.claim_generation_refund(id, gen.cost_usd).await {
        Ok(true) => {}
        Ok(false) => return 0.0, // refunded already, or never billed
        Err(e) => {
            warn!(generation_id = %id, error = %e, "refund: could not claim it");
            return 0.0;
        }
    }
    if let Some(key_id) = gen.key_id {
        if let Err(e) = db.atomic_charge_tokens(&key_id, -gen.cost_usd).await {
            warn!(generation_id = %id, error = %e, "refund: the key's quota could not be credited");
        }
    }
    let charged: Vec<crate::management::enforce::ChargedLimit> = gen
        .metadata
        .as_ref()
        .and_then(|m| serde_json::from_value(m.get("billing")?.get("limits")?.clone()).ok())
        .unwrap_or_default();
    crate::management::enforce::refund_limits(db, &charged, gen.cost_usd).await;
    info!(generation_id = %id, refunded_usd = gen.cost_usd, "refunded a generation that did not deliver");
    gen.cost_usd
}
