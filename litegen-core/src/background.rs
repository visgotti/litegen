//! What a replica does beside answering requests: [`start`] sets its loops
//! going, and [`Background::finish`] ends them at a stop.
//!
//! The loops take work as soon as they run: the poller claims jobs, the
//! webhook outbox claims deliveries. So a start calls [`start`] last, once
//! nothing can refuse it any more. A process that exited after that would keep
//! what it had claimed from the other replicas until its claims lapsed.

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::watch;
use tokio::task::JoinHandle;
use tokio::time::{timeout, timeout_at, Instant};
use tracing::{info, warn};

use crate::access::present::Presenting;
use crate::api::middleware::AppState;
use crate::proxy::{retention, storage, tenant_files, webhook};

/// How long the stop waits for a database that may have gone away, at each of
/// the steps that give something back.
const GIVE_BACK_LIMIT: Duration = Duration::from_secs(5);

/// A replica's loops, as far as a stop waits for them: the others hold
/// nothing, or let go of it by themselves.
pub struct Background {
    state: Arc<AppState>,
    poller: JoinHandle<()>,
    outbox: JoinHandle<()>,
}

/// Start every loop of this replica. `stop` holds the moment of the stop once
/// it has come: from then on none of them takes anything new.
pub fn start(state: &Arc<AppState>, stop: &watch::Receiver<Option<Instant>>) -> Background {
    let stopped = || {
        let mut stop = stop.clone();
        async move {
            let _ = stop.wait_for(Option::is_some).await;
        }
    };
    let (db, router, config) = (&state.db, &state.router, &state.router.config);
    let presenting = Presenting::of(state);

    // What another replica saves (settings, routes, models, providers) reaches
    // this one within 15 s, and within about a second when Redis is shared.
    crate::management::runtime::spawn_runtime_sync(state.clone(), Duration::from_secs(15), true);

    // The video and 3D jobs. It shares the router's store, so both observers
    // of a completion write through the same backend, and its webhooks carry
    // each app's files as the app's access mode hands them out.
    let poller = crate::proxy::spawn_poller(
        db.clone(),
        router.registry.clone(),
        state.secrets_key,
        state.mode,
        router.model3d_store.clone(),
        Some(presenting.clone()),
        stopped(),
    );

    // The webhook outbox's dispatcher (migration 029): it sends the due
    // deliveries of every replica's jobs, retries and a dead replica's
    // included.
    let context = webhook::SendContext::new(state.mode, Some(presenting.clone()), webhook::webhook_client(state.mode));
    let outbox = webhook::outbox().clone().spawn(db.clone(), context, stopped());

    // Each app's retention_days (docs/storage-access.md), in every store, and
    // the days litegen's own disk keeps what nobody set a time for. A start
    // says so: whoever learns of it from a picture that is gone is too late.
    if let Some(days) = retention::own_disk_days(&presenting) {
        info!(
            "litegen keeps files on its own disk, {}, and deletes each after {days} days: to keep them longer, set storage_access.retention_days (0: until \
             they are deleted) or LITEGEN_ASSET_RETENTION_DAYS, or keep them in a bucket (docs/storage-access.md)",
            config.image_storage.local_dir().display()
        );
    }
    retention::spawn_retention_sweep(presenting.clone());

    // What that disk holds and no generation names.
    if let Some(days) = config.image_storage.local_store_days() {
        retention::spawn_disk_sweep(presenting.clone(), config.image_storage.local_dir(), days);
    }

    // The files to delete (migration 031), such as a deleted app's: every
    // replica deletes the due ones, a dead replica's and its failed deletes
    // included, until they're gone. What it holds at the stop is due again
    // for the others.
    tenant_files::spawn_tenant_file_deleter(presenting, stopped());

    // MCP OAuth keeps short-lived rows (sign-in requests, codes, tokens):
    // clear out the expired ones hourly.
    if config.mcp.enabled && config.mcp.oauth.enabled {
        crate::mcp::oauth::spawn_purger(db.clone(), stopped());
    }

    // Billed requests record what they reserve (migration 030): this replica
    // renews its requests' leases and gives back the reservations whose
    // request can no longer finish, a crashed replica's included, from now
    // until the process ends (docs/scaling.md, "Reservations").
    crate::management::reservations::spawn_upkeep(db.clone());

    // What waits, for the metrics.
    if config.observability.metrics_enabled {
        crate::measures::spawn_counting(state.clone());
    }

    // What a stop or a crash left of the files that waited on disk for the
    // store, in S3 mode too.
    storage::spawn_spool_sweeper();

    Background { state: state.clone(), poller, outbox }
}

impl Background {
    /// End the stop, once the server has closed its connections: what still
    /// runs gets until `deadline` (the grace's end), and what this replica
    /// holds goes back to the others. It returns at most 10 s after the
    /// deadline.
    pub async fn finish(mut self, deadline: Instant) {
        // A billed request runs in a task of its own, which outlives its
        // connection: those still running get what is left of the grace too, then
        // are cut while the runtime still runs, so what they reserved is given
        // back before it goes away (at most 5 s more). Beside the steps below.
        let finishing = tokio::spawn(crate::shutdown::finish(deadline, GIVE_BACK_LIMIT));

        // The poller starts nothing new after the stop; the rows it is polling
        // get what is left of the grace, then are cut. Their claims are given
        // back below either way.
        if timeout_at(deadline, &mut self.poller).await.is_err() {
            warn!("the shutdown grace ran out while the poller was polling: its current rows are cut (server.shutdown_grace_secs)");
            self.poller.abort();
        }

        // The poller has stopped for good, so its claims are no use to anyone.
        // Give them back: the other replicas then poll these rows at their next
        // tick, not once the 30 s hold lapses. A failure only costs that wait,
        // so it is logged and never stops the shutdown.
        match timeout(GIVE_BACK_LIMIT, self.state.db.release_poll_claims(crate::shared::replica_id())).await {
            Ok(Ok(freed)) => info!(freed, "released this replica's poll claims"),
            Ok(Err(e)) => warn!(error = %e, "could not release this replica's poll claims; other replicas poll those rows once the claims lapse (30 s)"),
            Err(_) => warn!("releasing this replica's poll claims took more than 5 s; other replicas poll those rows once the claims lapse (30 s)"),
        }

        // The outbox's dispatcher stopped claiming at the signal. The webhook
        // attempts already sending get what is left of the grace; one still
        // waiting for its slot sends nothing, and every other delivery stays due
        // in the database, for another replica or for this one after its restart.
        if timeout_at(deadline, self.outbox).await.is_err() {
            warn!("the webhook outbox's dispatcher did not stop within the grace (server.shutdown_grace_secs)");
        }
        let still_sending = webhook::deliveries().drain(deadline).await;
        // Its claims on the deliveries it isn't sending go back, so the other
        // replicas send those at their next tick, not once the leases lapse. An
        // attempt still sending keeps its own until it ends or lapses (60 s), so
        // no other replica sends that delivery while it may still be on the
        // wire. As with the poll claims, a failure only costs that wait.
        match timeout(GIVE_BACK_LIMIT, webhook::outbox().release_claims(&self.state.db)).await {
            Ok(Ok(released)) => info!(freed = released.freed, kept = released.kept, "released this replica's webhook delivery claims"),
            Ok(Err(e)) => {
                warn!(error = %e, "could not release this replica's webhook delivery claims; other replicas send those deliveries once the claims lapse (60 s)")
            }
            Err(_) => {
                warn!("releasing this replica's webhook delivery claims took more than 5 s; other replicas send those deliveries once the claims lapse (60 s)")
            }
        }
        if !still_sending.is_empty() {
            warn!(
                count = still_sending.len(),
                generations = ?still_sending,
                "the shutdown grace ran out with webhook attempts still sending: they are cut, and their deliveries are sent again by another replica, or by this one after its restart (server.shutdown_grace_secs)"
            );
        }
        if let Ok(finished) = finishing.await {
            if finished.cut > 0 {
                warn!(
                    count = finished.cut,
                    "the shutdown grace ran out with billed requests still running: they are cut, and what they reserved is given back (server.shutdown_grace_secs)"
                );
            }
            if finished.left > 0 {
                warn!(
                    count = finished.left,
                    "the stop's tracked work (reservation releases, a submit's rows, request-log writes, a change that somebody was making) was still running 5 s after the grace: it is cut, and a sweep gives back the reservations it held once their leases lapse, about 2 minutes on; a change that was cut may be made by half (docs/RUNBOOK.md)"
                );
            }
        }
    }
}
