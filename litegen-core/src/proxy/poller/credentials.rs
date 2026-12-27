use super::*;

/// The key a generation's vendor job is reached with: that of the vendor
/// account the job ran on. A vendor knows a job only on the account that made
/// it; asked on another key it answers 401 or 404, and the poller would fail
/// and refund a job the vendor ran, and billed.
pub(crate) enum JobCredential {
    /// The gateway's own key for the provider.
    Platform,
    /// The org's own stored key for the provider.
    Org(crate::providers::ProviderCredentials),
    /// No key the job may be reached with now. Never stands in for the
    /// gateway's key: the reason is what a reaped row says.
    Unavailable(String),
}

impl JobCredential {
    /// What the registry's `*_provider_for_job` takes: `None` for the
    /// gateway's own instance, else the org's key; `Err` with the reason
    /// when there is no key the job may be reached with.
    pub(crate) fn into_request_credentials(self) -> Result<Option<crate::providers::ProviderCredentials>, String> {
        match self {
            JobCredential::Platform => Ok(None),
            JobCredential::Org(creds) => Ok(Some(creds)),
            JobCredential::Unavailable(why) => Err(why),
        }
    }
}

/// Choose the key `gen`'s vendor job is reached with ([`JobCredential`]), by
/// the account its row records it ran on (`metadata.vendor_account`, written
/// at submit):
///
/// - `"platform"`: the gateway's key, even after the org stores one of its own.
/// - `"org:{id}"` of the row's own org: that org's stored key for the row's
///   provider. A key removed since, or one that can't be read (no secrets
///   key, or a failed lookup, decrypt or parse), is `Unavailable`.
/// - nothing recorded (rows from before the submit recorded it): the org's
///   key if it stores one, else the gateway's. One that can't be read is
///   `Unavailable`. (The poller first gives a brand-new row
///   ACCOUNT_RECORD_GRACE_SECS to get its record: see `poll_row`.)
/// - any other account, another org's included: `Unavailable`.
///
/// `Unavailable` never falls back to the gateway's key, which knows no such
/// job: the poller skips the row, and a cancel leaves the vendor job running.
pub(crate) async fn resolve_job_credential(
    db: &Arc<dyn DatabaseStore>,
    secrets_key: Option<[u8; 32]>,
    gen: &crate::types::Generation,
) -> JobCredential {
    resolve_job_credential_logging(db, secrets_key, gen, true).await
}

/// [`resolve_job_credential`], warning of a key that can't be read (no
/// secrets key, or a failed lookup, decrypt or parse) only when `loud`, and
/// logging it at debug otherwise: the poller asks about a skipped row again
/// and again, and warns of it at its first skip and at each SKIP_WARNING_EVERY_SECS
/// mark of its age (`poll_row`).
pub(super) async fn resolve_job_credential_logging(
    db: &Arc<dyn DatabaseStore>,
    secrets_key: Option<[u8; 32]>,
    gen: &crate::types::Generation,
    loud: bool,
) -> JobCredential {
    let unreadable = || {
        JobCredential::Unavailable(format!(
            "timed out: the org's own key for {} could not be read, so litegen could not ask the vendor about this job",
            gen.provider
        ))
    };
    match recorded_vendor_account(gen) {
        Some("platform") => JobCredential::Platform,
        // Nothing recorded: the org's key if it stores one, else the gateway's.
        None => {
            let (Some(org_id), Some(key)) = (gen.org_id.as_deref(), secrets_key) else {
                return JobCredential::Platform;
            };
            match stored_org_credential(db, key, org_id, gen, loud).await {
                Ok(Some(creds)) => JobCredential::Org(creds),
                Ok(None) => JobCredential::Platform,
                Err(()) => unreadable(),
            }
        }
        // The org's own account: the org's key, or none at all. Any other
        // account (another org's, or one litegen doesn't know) gets no key.
        Some(account) => {
            let Some(org_id) = gen.org_id.as_deref().filter(|org| account.strip_prefix("org:") == Some(*org)) else {
                return JobCredential::Unavailable(
                    "this job ran on a vendor account that is neither its org's nor the gateway's, so litegen could not ask the vendor about it".into(),
                );
            };
            let Some(key) = secrets_key else {
                if loud {
                    warn!(generation_id = %gen.id, provider = %gen.provider, "poller: no secrets key is configured to read the org's provider credential");
                } else {
                    tracing::debug!(generation_id = %gen.id, provider = %gen.provider, "poller: no secrets key is configured to read the org's provider credential");
                }
                return unreadable();
            };
            match stored_org_credential(db, key, org_id, gen, loud).await {
                Ok(Some(creds)) => JobCredential::Org(creds),
                Ok(None) => JobCredential::Unavailable(format!(
                    "the org's own key for {} was removed, so litegen could not ask the vendor about this job",
                    gen.provider
                )),
                Err(()) => unreadable(),
            }
        }
    }
}

/// The vendor account `gen`'s row records its job ran on
/// (`metadata.vendor_account`), if the submit has recorded one.
pub(super) fn recorded_vendor_account(gen: &crate::types::Generation) -> Option<&str> {
    gen.metadata.as_ref().and_then(|m| m.get("vendor_account")).and_then(|v| v.as_str())
}

/// `org_id`'s own stored key for `gen.provider`, decrypted: `Ok(None)` when
/// the org stores none, `Err` when the lookup, the decrypt or the parse
/// failed (each logged here).
async fn stored_org_credential(
    db: &Arc<dyn DatabaseStore>,
    key: [u8; 32],
    org_id: &str,
    gen: &crate::types::Generation,
    // Warn of a failure, else log it at debug (`resolve_job_credential_logging`).
    loud: bool,
) -> Result<Option<crate::providers::ProviderCredentials>, ()> {
    let failed = |what: &str, error: &dyn std::fmt::Display| {
        if loud {
            warn!(generation_id = %gen.id, provider = %gen.provider, error = %error, "poller: the org's provider credential {what}");
        } else {
            tracing::debug!(generation_id = %gen.id, provider = %gen.provider, error = %error, "poller: the org's provider credential {what}");
        }
    };
    let (ct, nonce) = match db.get_org_provider_credential(org_id, &gen.provider).await {
        Ok(Some(sealed)) => sealed,
        Ok(None) => return Ok(None),
        Err(e) => {
            failed("could not be looked up", &e);
            return Err(());
        }
    };
    let plaintext = crate::auth::secrets::decrypt(&key, &ct, &nonce).map_err(|e| failed("could not be decrypted", &e))?;
    let val = serde_json::from_slice::<serde_json::Value>(&plaintext).map_err(|e| failed("is corrupt", &e))?;
    Ok(Some(crate::providers::ProviderCredentials::from_json(&val)))
}
