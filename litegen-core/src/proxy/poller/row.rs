use super::*;

/// Terminalise a stuck generation as `failed` so it leaves the active window.
///
/// Guarded on the row still being in flight: a reap decision is made from a row
/// list fetched at the top of the tick, and `GET /v1/models3d/{id}` can have
/// terminalised the row since. Without the guard a generation that already
/// returned a mesh to its caller is flipped to `failed` with `result_url` NULL.
pub(super) async fn reap_generation(db: &Arc<dyn DatabaseStore>, gen_id: &str, reason: &str, notify: &Notify<'_>) {
    match db
        .update_generation_if_active(
            gen_id, "failed", 0, None, Some(reason), Some(chrono::Utc::now()), None,
        )
        .await
    {
        Ok(w) if w.owns_outcome() => {}
        Ok(_) => {
            // Another observer terminalised it first; it owns the log update.
            info!(generation_id = %gen_id, "poller: not reaping an already-terminal generation");
            return;
        }
        Err(e) => {
            // Still active, so the next tick reaps it again — and marks the log then.
            warn!(generation_id = %gen_id, error = %e, "poller: failed to reap stuck generation");
            return;
        }
    }
    // A reap is a terminal transition like any other: the request log (same
    // id) must not keep reading `pending` for a generation that has failed,
    // and what it was billed goes back.
    settle_terminal(db, gen_id, "failed", Some(reason)).await;
    forget_router_job(notify.presenting, gen_id).await;
    // And its webhook goes out, as for any other end: a caller waiting on it
    // would otherwise wait forever.
    if let Ok(Some(row)) = db.get_generation(gen_id).await {
        dispatch_terminal_webhook(db, notify.wh_client, notify.mode, row, notify.presenting.cloned()).await;
    }
}

/// Result of polling one row, normalised across modalities so the reaper, DB
/// update, and webhook dispatch stay modality-agnostic. A completed video or
/// 3D row always carries `assets`: the clip `rehost_video` kept, or every
/// mesh (see the mesh guard in the `model3d` branch below).
struct PollOutcome {
    status: GenerationStatus,
    progress: u8,
    result_url: Option<String>,
    error: Option<String>,
    /// Video and 3D: the re-hosted asset list, persisted to `metadata.assets`.
    assets: Option<serde_json::Value>,
}

/// Shared poll-error policy: a non-retryable upstream error fails the row now
/// (the job is gone and retrying cannot recover it); a retryable one is left
/// alone unless the row is past MAX_ACTIVE_AGE.
async fn handle_poll_error(
    db: &Arc<dyn DatabaseStore>,
    gen: &crate::types::Generation,
    e: &crate::providers::ProviderError,
    over_age: bool,
    notify: &Notify<'_>,
) {
    if !e.is_retryable() {
        warn!(generation_id = %gen.id, error = %e, "poller: non-retryable poll error, marking failed");
        reap_generation(db, &gen.id, &e.to_string(), notify).await;
    } else if over_age {
        warn!(generation_id = %gen.id, error = %e, "poller: poll failing past max age, reaping");
        reap_generation(db, &gen.id, "timed out awaiting provider", notify).await;
    } else {
        warn!(generation_id = %gen.id, error = %e, "poller: poll_status failed, will retry");
    }
}

/// One row's poll: its vendor's status, and on a terminal one the guarded
/// write, the log update and the webhook.
// The tick's shared handles plus the row, from its one call site.
#[allow(clippy::too_many_arguments)]
pub(super) async fn poll_row(
    db: &Arc<dyn DatabaseStore>,
    registry: &Arc<ProviderRegistry>,
    secrets_key: Option<[u8; 32]>,
    mode: crate::config::Mode,
    model3d_store: &Arc<dyn crate::proxy::storage::ImageStorage>,
    wh_client: &reqwest::Client,
    presenting: Option<&crate::access::present::Presenting>,
    gen: crate::types::Generation,
    // Whether the row is older than MAX_ACTIVE_AGE on the database's clock.
    // Rows that can never advance are reaped once they are, so they stop
    // taking a share of every tick's claim (see reap_generation).
    over_age: bool,
    // How long a vendor has to answer each status check (STATUS_ANSWER_BUDGET).
    answer_budget: std::time::Duration,
    // Whether the row is younger than ACCOUNT_RECORD_GRACE_SECS on the
    // database's clock.
    just_made: bool,
    // The multiple of SKIP_WARNING_EVERY_SECS the row's age has passed.
    skip_mark: i64,
) {
    // A reap notifies as every other terminal transition does.
    let notify = &Notify { wh_client, mode, presenting };

    // A new row of an org may not carry its vendor account yet: the submit
    // records it just after the insert. Read as a row from before litegen
    // recorded one, it would be polled on a guessed key, so it waits for the
    // next tick. A row that can only run on the gateway's key (no org, or no
    // secrets key to read an org's key with) has nothing to guess and is
    // polled at once. (The database gives a row with no org the default
    // org, so here the secrets key is what usually decides.)
    if just_made && gen.org_id.is_some() && secrets_key.is_some() && recorded_vendor_account(&gen).is_none() {
        info!(generation_id = %gen.id, "poller: a new generation's vendor account isn't recorded yet, skipping it this tick");
        return;
    }

    // The key of the vendor account this job ran on (`resolve_job_credential`):
    // `None` is the gateway's own instance. With no key of that account to
    // use now, the job is not asked about on another account's, which would
    // answer 404 and fail a job the vendor ran: it is skipped this tick, and
    // past the maximum age reaped with the reason.
    // Skipped every tick, such a row warns at its first skip and at the first
    // poll past each SKIP_WARNING_EVERY_SECS mark of its age, with what failed,
    // and logs at debug between them; its reap always warns. The row records
    // the mark it warned at, so each mark warns once whichever replica polls.
    let mut loud = over_age;
    let mut resolved = resolve_job_credential_logging(db, secrets_key, &gen, loud).await;
    // A database that can't record the mark warns: never a skip unsaid.
    if !loud && matches!(resolved, JobCredential::Unavailable(_)) && db.note_poll_skip_warning(&gen.id, skip_mark).await.unwrap_or(true) {
        // This poll warns: the key is asked for again, out loud, so the
        // warning says what failed (a lookup, a decrypt, a parse).
        loud = true;
        resolved = resolve_job_credential_logging(db, secrets_key, &gen, loud).await;
    }
    let app_creds = match resolved.into_request_credentials() {
        Ok(creds) => creds,
        Err(why) => {
            if over_age {
                warn!(generation_id = %gen.id, provider = %gen.provider, reason = %why, "poller: no key of the account this job ran on past max age, reaping");
                reap_generation(db, &gen.id, &why, notify).await;
            } else if loud {
                warn!(generation_id = %gen.id, provider = %gen.provider, reason = %why, "poller: no key of the account this job ran on, skipping it until there is one (this warns at the first skip and at each 10 minutes of the job's age)");
            } else {
                tracing::debug!(generation_id = %gen.id, provider = %gen.provider, reason = %why, "poller: no key of the account this job ran on, skipping it this tick");
            }
            return;
        }
    };

    // A finished 3D job's delivery claim, or a finished video's, held until
    // the outcome is written.
    let mut delivery_claim: Option<crate::proxy::delivery_lease::DeliveryClaim> = None;

    let outcome: Option<PollOutcome> = match gen.media_type.as_str() {
        "video" => {
            let provider = match registry
                .video_provider_for_request(&gen.provider, app_creds)
                .await
            {
                Some(p) => p,
                None => {
                    if over_age {
                        warn!(generation_id = %gen.id, provider = %gen.provider, "poller: provider not found past max age, reaping");
                        reap_generation(db, &gen.id, "provider no longer configured", notify).await;
                    } else {
                        warn!(generation_id = %gen.id, provider = %gen.provider, "poller: provider not found, skipping");
                    }
                    return;
                }
            };

            let provider_job_id = match &gen.provider_job_id {
                Some(id) => id.clone(),
                None => {
                    if over_age {
                        warn!(generation_id = %gen.id, "poller: no provider_job_id past max age, reaping");
                        reap_generation(db, &gen.id, "no provider job id was recorded", notify).await;
                    } else {
                        warn!(generation_id = %gen.id, "poller: no provider_job_id, skipping");
                    }
                    return;
                }
            };

            let handle = VideoGenerationHandle {
                provider_job_id,
                provider: gen.provider.clone(),
                model: gen.model.clone(),
            };

            // Kept or not as the request decided at submit. A finished video
            // that is kept is claimed before any of it is downloaded: one
            // observer keeps it; the others stand aside and write `processing`.
            let keep = crate::access::row_keeps_outputs(gen.metadata.as_ref());
            let mut poll = match crate::proxy::router::poll_video_claimed(
                &provider, &handle, keep, db, &gen.id, crate::proxy::delivery_lease::Observer::Poller, Some(answer_budget),
            ).await {
                Ok((p, claim)) => {
                    delivery_claim = claim;
                    p
                }
                Err(e) => {
                    handle_poll_error(db, &gen, &e, over_age, notify).await;
                    return;
                }
            };

            // Keep a finished video on litegen storage now, in the tick that
            // saw it finish: the vendor's URL may expire within the hour.
            if poll.status == GenerationStatus::Completed {
                let default_aws = crate::config::AwsConfig::default();
                let aws = presenting.map_or(&default_aws, |p| &p.router.config.aws);
                let (store, prefix) = match gen.app_id.as_deref().filter(|_| keep) {
                    Some(app_id) => match crate::api::handlers::app_store_for_writing(db, secrets_key, aws, tenant_bucket(mode, presenting), app_id).await {
                        Ok(found) => found.unwrap_or_else(|| (model3d_store.clone(), None)),
                        // Its bucket is down and litegen's store may not stand
                        // in: the video waits for it, up to the maximum age.
                        Err(reason) => {
                            if over_age {
                                reap_generation(db, &gen.id, &format!("the video finished but could not be kept: {reason}"), notify).await;
                            } else {
                                warn!(generation_id = %gen.id, reason = %reason, "poller: finished video has nowhere to be kept yet, will retry");
                            }
                            return;
                        }
                    },
                    None => (model3d_store.clone(), None),
                };
                // The bytes move on: no copy of a video that may be 1 GiB.
                let data = poll.video_data.take();
                let public_only = !presenting.is_some_and(|p| p.router.config.storage_access.unchecked_vendor_hosts);
                let keeping = crate::proxy::router::rehost_video(
                    &store, prefix.as_deref(), &gen.id,
                    data, poll.video_url.as_deref(), poll.content_type.as_deref(), keep, public_only,
                );
                let stored = match delivery_claim.as_ref() {
                    Some(claim) => claim.renewing_while(keeping).await,
                    None => keeping.await,
                };
                match stored {
                    Ok(stored) => Some(PollOutcome {
                        status: poll.status,
                        progress: poll.progress,
                        result_url: Some(stored.url),
                        error: poll.error,
                        assets: Some(serde_json::json!({ "assets": [stored.asset] })),
                    }),
                    // Nothing litegen can keep: the generation has failed, and
                    // it ends now as any vendor failure does (refund, webhook).
                    Err(crate::proxy::router::RehostError::Permanent(why)) => Some(PollOutcome {
                        status: GenerationStatus::Failed,
                        progress: poll.progress,
                        result_url: None,
                        error: Some(format!("the video finished but could not be kept: {why}")),
                        assets: None,
                    }),
                    Err(e) => {
                        if over_age {
                            warn!(generation_id = %gen.id, error = %e, "poller: video still could not be kept past max age, reaping");
                            reap_generation(db, &gen.id, &format!("the video finished but could not be kept: {e}"), notify).await;
                        } else {
                            warn!(generation_id = %gen.id, error = %e, "poller: finished video could not be kept, will retry");
                        }
                        return;
                    }
                }
            } else {
                Some(PollOutcome {
                    status: poll.status,
                    progress: poll.progress,
                    result_url: poll.video_url,
                    error: poll.error,
                    assets: None,
                })
            }
        }
        "model3d" => {
            let provider = match registry
                .model3d_provider_for_request(&gen.provider, app_creds)
                .await
            {
                Some(p) => p,
                None => {
                    if over_age {
                        warn!(generation_id = %gen.id, provider = %gen.provider, "poller: 3d provider not found past max age, reaping");
                        reap_generation(db, &gen.id, "provider no longer configured", notify).await;
                    } else {
                        warn!(generation_id = %gen.id, provider = %gen.provider, "poller: 3d provider not found, skipping");
                    }
                    return;
                }
            };
            let provider_job_id = match gen.provider_job_id.clone() {
                Some(id) => id,
                None => {
                    if over_age {
                        warn!(generation_id = %gen.id, "poller: no provider_job_id past max age, reaping");
                        reap_generation(db, &gen.id, "no provider job id was recorded", notify).await;
                    } else {
                        warn!(generation_id = %gen.id, "poller: no provider_job_id, skipping");
                    }
                    return;
                }
            };
            let mut handle = crate::providers::Model3dGenerationHandle {
                provider_job_id,
                provider: gen.provider.clone(),
                model: gen.model.clone(),
                stage_context: gen
                    .metadata
                    .as_ref()
                    .and_then(|m| m.get("stage_context").cloned()),
            };
            // What the delivery must do, read off the row: the poller cannot
            // see the router's job map.
            let delivery = crate::proxy::model3d_deliver::DeliveryPlan::from_row(&gen);
            // An adapter that downloads a finished job's files asks the gate
            // first, so the poller downloads only what it delivers, and holds
            // no files while it waits for a slot. A job that keeps nothing
            // hands out the vendor's links, so its adapter only checks them.
            let gate = crate::proxy::delivery_lease::DeliveryGate::new(db, &gen.id, crate::proxy::delivery_lease::Observer::Poller)
                .links_only(delivery.keep_nothing);
            // The vendor has STATUS_ANSWER_BUDGET to answer, until the
            // adapter asks the gate (AnswerBudget).
            let check = AnswerBudget::gated(Some(answer_budget), &gate);
            let mut poll = match check.answer(provider.poll_status_gated(&handle, &check)).await {
                Ok(p) => p,
                Err(e) => {
                    handle_poll_error(db, &gen, &e, over_age, notify).await;
                    return;
                }
            };
            // A vendor flow's next billed stage, or its new continuation
            // state — the same bookkeeping the client's poll applies. A
            // start the vendor is slow to answer leaves this poll at the
            // budget, and goes on, on a task of its own, to be recorded.
            let advanced = AnswerBudget::whole(Some(answer_budget)).answer(async {
                crate::proxy::model3d_stages::advance(db, &provider, &gen.id, &mut handle, &mut poll, "poller").await;
                Ok::<(), crate::providers::ProviderError>(())
            }).await;
            if let Err(e) = advanced {
                handle_poll_error(db, &gen, &e, over_age, notify).await;
                return;
            }

            // A finished job is delivered by one observer: the poller only
            // if it claims the delivery. It waits for a slot; a lease
            // another observer holds makes it stand aside this tick. An
            // adapter that never asked the gate is claimed for here.
            match gate.into_outcome() {
                crate::proxy::delivery_lease::GateState::Claimed(claim) => delivery_claim = Some(claim),
                crate::proxy::delivery_lease::GateState::Refused => {
                    info!(generation_id = %gen.id, "poller: another observer is delivering this 3d job");
                    crate::proxy::model3d_deliver::stand_aside(&mut poll);
                }
                crate::proxy::delivery_lease::GateState::NotAsked if crate::proxy::model3d_deliver::needs_delivery(&poll) => {
                    delivery_claim = crate::proxy::delivery_lease::claim_delivery(
                        db, &gen.id, crate::proxy::delivery_lease::Observer::Poller,
                    ).await;
                    if delivery_claim.is_none() {
                        info!(generation_id = %gen.id, "poller: another observer is delivering this 3d job");
                        crate::proxy::model3d_deliver::stand_aside(&mut poll);
                    }
                }
                crate::proxy::delivery_lease::GateState::NotAsked => {}
            }

            // Re-host NOW, in the same tick that observed completion: several
            // vendors expire their download URLs within minutes, so the bytes
            // `poll` already carries must be moved to litegen-owned storage
            // before the next poll cycle rather than deferred.
            // Normalise, measure and fill in the promised containers BEFORE
            // rehost — the step the client's poll runs too, by the plan read
            // off the row above.
            let requested = delivery.requested_formats.clone();
            let keep = !delivery.keep_nothing;
            // The server's `mesh.draco` settings, from the router's config,
            // as the client's poll reads them.
            let draco = presenting.map_or_else(|| crate::config::DracoConfig::default().options(), |p| p.router.config.mesh.draco.options());
            crate::proxy::model3d_deliver::deliver_poll(&mut poll, delivery, &gen.id, draco).await;
            // Keeping nothing: the vendor's own files are the answer, or there is none.
            let handed_out = if !keep && poll.status == GenerationStatus::Completed {
                match crate::proxy::router::keep_nothing_model3d_assets(&poll.files) {
                    Ok(a) => Some(a),
                    Err(why) => {
                        poll.status = GenerationStatus::Failed;
                        poll.error = Some(why);
                        None
                    }
                }
            } else {
                None
            };

            let assets = if handed_out.is_some() {
                handed_out
            } else if poll.status == GenerationStatus::Completed && !poll.files.is_empty() {
                // Per-app BYO bucket (and its configured prefix) if the app set
                // one up, else the shared global store passed in by the caller.
                let default_aws = crate::config::AwsConfig::default();
                let aws = presenting.map_or(&default_aws, |p| &p.router.config.aws);
                let (store, prefix) = match gen.app_id.as_deref() {
                    Some(app_id) => match crate::api::handlers::app_store_for_writing(db, secrets_key, aws, tenant_bucket(mode, presenting), app_id).await {
                        Ok(found) => found.unwrap_or_else(|| (model3d_store.clone(), None)),
                        // Its bucket is down and litegen's store may not stand
                        // in: the mesh waits for it, up to the maximum age.
                        Err(reason) => {
                            if over_age {
                                reap_generation(db, &gen.id, &format!("could not store the 3d assets: {reason}"), notify).await;
                            } else {
                                warn!(generation_id = %gen.id, reason = %reason, "poller: finished 3d job has nowhere to be kept yet, will retry");
                            }
                            return;
                        }
                    },
                    None => (model3d_store.clone(), None),
                };
                // The files move on to the store, never copied.
                match crate::proxy::router::rehost_model3d_files(
                    &store, prefix.as_deref(), &gen.id, std::mem::take(&mut poll.files),
                ).await {
                    Ok(a) => Some(a),
                    Err(e) => {
                        // Storage failure is retryable — leave the row
                        // non-terminal so the next tick tries again rather
                        // than reporting a completed generation with no mesh.
                        // But not forever: this `continue` skips the
                        // over-age reap at the end of the loop, so a store
                        // that never recovers (revoked BYO bucket key) would
                        // keep the row re-downloading and re-converting every
                        // tick and holding a slot in every tick's claim.
                        if over_age {
                            warn!(generation_id = %gen.id, error = %e, "poller: 3d asset upload still failing past max age, reaping");
                            reap_generation(db, &gen.id, &format!("could not store the 3d assets: {e}"), notify).await;
                        } else {
                            warn!(generation_id = %gen.id, error = %e, "poller: 3d asset upload failed, will retry");
                        }
                        return;
                    }
                }
            } else {
                None
            };

            // Contract: a completed generation ALWAYS carries a mesh. If the
            // provider reported success without one, that is a failure, not a
            // degraded success — a paid generation the caller cannot use. This
            // mirrors `get_3d_status` exactly so the two paths that can observe
            // completion never disagree about the same job.
            //
            // This is routed through the normal terminal `PollOutcome` tail
            // (status: Failed) rather than `reap_generation` + `continue`.
            // `reap_generation` is for rows that are stuck or unreachable —
            // no provider configured, no job id recorded, over-age with no
            // terminal status — which genuinely have no provider verdict to
            // report. A provider that answered `Completed` without a mesh DID
            // give a verdict; it's just a failed one. Treating it as a normal
            // terminal `Failed` (rather than a reap) is the more correct
            // classification on its own, and it has the side effect of
            // running the same webhook-dispatch path a provider-reported
            // `Failed` gets — a caller watching webhooks, not polling, must
            // still learn this generation failed. Do not "simplify" this back
            // to `reap_generation`; that would silently drop the webhook.
            // GLB first, matching `Model3dGenerationResponse::mesh()` — with
            // several containers delivered, `result_url` must not depend on
            // which one the adapter happened to push first.
            let mesh_url = assets.as_ref().and_then(|a| {
                let meshes = || a.iter().filter(|x| x.kind == crate::types::Model3dAssetKind::Mesh);
                meshes()
                    .find(|x| x.format.eq_ignore_ascii_case(crate::types::DEFAULT_MODEL3D_FORMAT))
                    .or_else(|| meshes().next())
                    .map(|m| m.url.clone())
            });
            let mesh_missing = poll.status == GenerationStatus::Completed && mesh_url.is_none();

            // The second half of the same contract: every container the
            // caller was promised at submit must be present, not merely one
            // mesh. Read back off the row because the poller cannot see the
            // router's in-flight job map. Same reasoning as the mesh guard
            // above — a partial delivery is a paid generation the caller
            // cannot use, so it takes the terminal `Failed` tail (and thus
            // the webhook) rather than being reported as success. `requested`
            // is the same binding the synthesis step above read, so what is
            // enforced here is exactly what was attempted there.
            let missing = if poll.status == GenerationStatus::Completed {
                let delivered: Vec<String> = assets.as_ref().map(|a| {
                    a.iter()
                        .filter(|x| x.kind == crate::types::Model3dAssetKind::Mesh)
                        .map(|x| x.format.to_ascii_lowercase())
                        .collect()
                }).unwrap_or_default();
                crate::types::missing_model3d_formats(&requested, &delivered)
            } else {
                Vec::new()
            };

            if mesh_missing || !missing.is_empty() {
                let reason = if mesh_missing {
                    "provider reported success without a mesh asset".to_string()
                } else {
                    format!(
                        "provider did not return the requested format(s): {}",
                        missing.join(", ")
                    )
                };
                warn!(generation_id = %gen.id, reason = %reason, "poller: failing the 3d row");
                Some(PollOutcome {
                    status: GenerationStatus::Failed,
                    progress: poll.progress,
                    result_url: None,
                    error: Some(reason),
                    assets: None,
                })
            } else {
                Some(PollOutcome {
                    status: poll.status,
                    progress: poll.progress,
                    result_url: mesh_url,
                    error: poll.error,
                    // The terminal write merges into metadata, so submit's
                    // keys survive; `requested_formats` is re-stated so a row
                    // whose submit-time write was lost still carries it.
                    assets: assets.map(|a| serde_json::json!({
                        "assets": a,
                        "requested_formats": requested,
                    })),
                })
            }
        }
        "image" => {
            // A late image (docs/async-images.md): a job the vendor took
            // after the call that submitted it had answered.
            let provider = match registry.image_provider_for_request(&gen.provider, app_creds).await {
                Some(p) => p,
                None => {
                    if over_age {
                        reap_generation(db, &gen.id, "provider no longer configured", notify).await;
                    } else {
                        warn!(generation_id = %gen.id, provider = %gen.provider, "poller: image provider not found, skipping");
                    }
                    return;
                }
            };
            // A row written `completed` at once that lost that write has no
            // job to ask about: past max age it is reaped, not skipped forever.
            let Some(job) = gen.provider_job_id.clone() else {
                if over_age {
                    reap_generation(db, &gen.id, "no provider job id was recorded", notify).await;
                } else {
                    warn!(generation_id = %gen.id, "poller: image row with no vendor job, skipping");
                }
                return;
            };
            let resume = gen
                .metadata
                .as_ref()
                .and_then(|m| m.pointer("/image_job/resume"))
                .filter(|v| !v.is_null())
                .cloned();
            // The vendor hands the image over in the same call: it has
            // STATUS_ANSWER_BUDGET to say whether the image is done, and the
            // image's download, once it starts, is not counted (AnswerBudget).
            match AnswerBudget::whole(Some(answer_budget)).answer(provider.poll_job(&gen.model, &job, resume.as_ref())).await {
                Ok(crate::providers::ImageJobPoll::Running) => Some(PollOutcome {
                    status: GenerationStatus::Processing,
                    progress: 50,
                    result_url: None,
                    error: None,
                    assets: None,
                }),
                Ok(crate::providers::ImageJobPoll::Failed(why)) => Some(PollOutcome {
                    status: GenerationStatus::Failed,
                    progress: 0,
                    result_url: None,
                    error: Some(why),
                    assets: None,
                }),
                Ok(crate::providers::ImageJobPoll::Done(output)) => {
                    let default_aws = crate::config::AwsConfig::default();
                    let aws = presenting.map_or(&default_aws, |p| &p.router.config.aws);
                    match keep_late_image(db, secrets_key, aws, tenant_bucket(mode, presenting), model3d_store, &gen, output).await {
                        Ok(assets) => Some(PollOutcome {
                            status: GenerationStatus::Completed,
                            progress: 100,
                            result_url: assets.first().map(|a| a.url.clone()),
                            error: None,
                            assets: Some(serde_json::json!({ "assets": assets })),
                        }),
                        // Its bucket is down and litegen's store may not stand
                        // in: the image waits for it, up to the maximum age.
                        Err(reason) => {
                            if over_age {
                                reap_generation(db, &gen.id, &format!("the image finished but could not be kept: {reason}"), notify).await;
                            } else {
                                warn!(generation_id = %gen.id, reason = %reason, "poller: finished image has nowhere to be kept yet, will retry");
                            }
                            return;
                        }
                    }
                }
                Err(e) => {
                    handle_poll_error(db, &gen, &e, over_age, notify).await;
                    return;
                }
            }
        }
        other => {
            // Only video, 3D and late images are async; a row of any other
            // kind still active here lost its write, and past max age it is
            // reaped rather than skipped forever.
            if over_age {
                warn!(generation_id = %gen.id, media_type = %other, "poller: a row with no async provider is past max age, reaping");
                reap_generation(db, &gen.id, "no async provider drives this generation", notify).await;
            } else {
                warn!(generation_id = %gen.id, media_type = %other, "poller: no async provider for media type, skipping");
            }
            return;
        }
    };
    let Some(outcome) = outcome else { return };

    let is_terminal = matches!(
        outcome.status,
        GenerationStatus::Completed | GenerationStatus::Failed | GenerationStatus::Cancelled
    );

    // A row that is reachable and polling cleanly but still hasn't reached a
    // terminal state after MAX_ACTIVE_AGE is treated as stuck and reaped.
    if !is_terminal && over_age {
        warn!(generation_id = %gen.id, "poller: still non-terminal past max age, reaping");
        reap_generation(db, &gen.id, "timed out: no terminal status within max active age", notify).await;
        return;
    }
    let completed_at = if is_terminal {
        Some(chrono::Utc::now())
    } else {
        None
    };

    let status_str = outcome.status.to_string();
    // ONE guarded, atomic write: status + result_url + assets together, and
    // only while the row is still in flight. `GET /v1/models3d/{id}` is the
    // other terminal observer and the SDK polls it faster than this loop
    // ticks, so an unguarded write here would overturn a decided outcome
    // (resurrect a cancel, revert a completed row to `processing`) and a
    // split write could leave a row `completed` with no mesh.
    let write = match db.update_generation_if_active(
        &gen.id,
        &status_str,
        outcome.progress as i32,
        outcome.result_url.as_deref(),
        outcome.error.as_deref(),
        completed_at,
        outcome.assets.as_ref(),
    ).await {
        Ok(w) => w,
        Err(e) => {
            warn!(generation_id = %gen.id, error = %e, "poller: update_generation_if_active failed");
            return;
        }
    };
    // The outcome is written (or lost to another observer's): the claim
    // has done its job, and releasing it now frees a row this write did
    // not settle for the next tick.
    drop(delivery_claim);
    if !write.owns_outcome() {
        // The other observer terminalised this row between this tick's claim
        // of it and now. It owns the log update and the webhook; doing
        // either here would duplicate them.
        info!(generation_id = %gen.id, "poller: row already terminal, leaving it to the observer that wrote it");
        return;
    }
    // This tick read the row, so a row gone now went with its org or app,
    // deleted while the job was delivered: what the delivery stored is
    // recorded for deletion (migration 031).
    if write == crate::db::GenerationWrite::Missing && is_terminal {
        crate::proxy::tenant_files::record_files_of_a_vanished_generation(
            &**db, &gen.id, gen.org_id.as_deref(), gen.app_id.as_deref(), outcome.result_url.as_deref(), outcome.assets.as_ref(),
        )
        .await;
    }

    // The submit handler logged this request `pending` under the same id;
    // move that row to the outcome too, or `/v1/logs` reads `pending`
    // forever. Best-effort: the generation row above is the source of truth.
    if is_terminal {
        settle_terminal(db, &gen.id, &status_str, outcome.error.as_deref()).await;
        forget_router_job(presenting, &gen.id).await;
    }

    info!(
        generation_id = %gen.id,
        status = %status_str,
        progress = %outcome.progress,
        "poller: updated generation status"
    );

    // Dispatch webhook if terminal and the key has a webhook_url. Reaching
    // here means THIS observer wrote the terminal row (`wrote` above), so
    // the delivery fires exactly once whichever path won the race.
    if is_terminal {
        // The webhook payload must carry the assets the same row now has:
        // building it from the pre-poll snapshot with `..gen` shipped
        // `metadata: None`, so a webhook consumer got `result_url` and no
        // preview/polycount while `GET /v1/generations/{id}` had both.
        let metadata = outcome.assets.clone().or_else(|| gen.metadata.clone());
        let updated_gen = crate::types::Generation {
            status: outcome.status,
            progress: outcome.progress as i32,
            result_url: outcome.result_url,
            error_message: outcome.error,
            completed_at,
            metadata,
            ..gen
        };
        dispatch_terminal_webhook(db, wh_client, mode, updated_gen, presenting.cloned()).await;
    }
}

/// The job has ended, by this replica's own terminal write: if this replica's
/// router took its submit, the router lets it go now. A client's poll then
/// answers from the row, as on any other replica, and the map holds no job
/// (and no provider instance) that has ended. The router also lets any job go
/// past its maximum age.
async fn forget_router_job(presenting: Option<&crate::access::present::Presenting>, id: &str) {
    if let Some(presenting) = presenting {
        presenting.router.forget_video_job(id).await;
        presenting.router.forget_model3d_job(id).await;
    }
}

/// Whose this deployment's app buckets are (`handlers::tenant_bucket`): by the
/// poller's mode, with the tests' switch read from the router's config when
/// the poller has one.
pub(super) fn tenant_bucket(mode: crate::config::Mode, presenting: Option<&crate::access::present::Presenting>) -> crate::api::handlers::TenantBucket {
    crate::api::handlers::tenant_bucket(mode, presenting.map(|p| p.router.config.as_ref()))
}

/// A late image's files, kept where the call would have kept them: the app's
/// own bucket, else litegen's store, at `{prefix}/{id}/image_{i}.{format}`.
pub(super) async fn keep_late_image(
    db: &Arc<dyn DatabaseStore>,
    secrets_key: Option<[u8; 32]>,
    aws: &crate::config::AwsConfig,
    tenant: crate::api::handlers::TenantBucket,
    litegen_store: &Arc<dyn crate::proxy::storage::ImageStorage>,
    gen: &crate::types::Generation,
    mut output: crate::providers::GenerationOutput,
) -> Result<Vec<crate::types::GenerationAsset>, String> {
    let (store, prefix) = match gen.app_id.as_deref() {
        Some(app_id) => crate::api::handlers::app_store_for_writing(db, secrets_key, aws, tenant, app_id)
            .await?
            .unwrap_or_else(|| (litegen_store.clone(), None)),
        None => (litegen_store.clone(), None),
    };
    let root = prefix.as_deref().unwrap_or(crate::proxy::storage::IMAGE_RESULT_PATH_PREFIX).trim_matches('/').to_string();
    let more = std::mem::take(&mut output.more);
    let mut assets = Vec::with_capacity(1 + more.len());
    for (i, image) in std::iter::once(output).chain(more).enumerate() {
        // The bytes say what they are; an adapter's label can be wrong (L9).
        let content_type = crate::proxy::router::image_content_type(&image.data).map_or_else(|| image.content_type.clone(), str::to_string);
        let format = crate::proxy::storage::image_format(&content_type);
        let key = format!("{root}/{}/image_{i}.{format}", gen.id);
        // Measured first: the bytes then move into the store, never copied.
        let size = image::ImageReader::new(std::io::Cursor::new(&image.data))
            .with_guessed_format()
            .ok()
            .and_then(|r| r.into_dimensions().ok());
        let (len, sha256) = (image.data.len() as u64, crate::proxy::router::sha256_hex(&image.data));
        let url = store
            .put(&key, &bytes::Bytes::from(image.data), &content_type)
            .await
            .map_err(|e| format!("storing image {i}: {e}"))?;
        assets.push(crate::types::GenerationAsset {
            expires_at: None,
            index: i as u32,
            kind: "image".into(),
            format: format.into(),
            url,
            size_bytes: Some(len),
            sha256: Some(sha256),
            width: size.map(|s| s.0),
            height: size.map(|s| s.1),
            duration_s: None,
            fps: None,
            has_audio: None,
            kept: true,
        });
    }
    Ok(assets)
}
