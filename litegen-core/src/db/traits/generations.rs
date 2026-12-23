/// Outcome of a guarded write through
/// [`GenerationStore::update_generation_if_active`].
///
/// The three cases are NOT interchangeable: two of them mean "nothing was
/// written", but only one of them means somebody else is going to finish the
/// job. Callers use this to decide whether they still own the generation's
/// request-log update and its terminal webhook.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GenerationWrite {
    /// The row was in flight and this caller wrote it. This caller owns the
    /// request-log update and the terminal webhook.
    Written,
    /// The row had already left `pending`/`processing`: another observer
    /// decided this generation, and IT owns the log update and the webhook.
    /// Writing either here would overturn a decision or double-deliver.
    AlreadyTerminal,
    /// No such row yet. The 3D/video submit handler inserts the generation row
    /// from a spawned task, so a fast first poll can legitimately outrun it.
    /// Nothing was written and there is no competing observer — the caller
    /// still owns the request log (which IS already there, written `pending`
    /// just before), and the poller will drive the row once it appears.
    Missing,
}

impl GenerationWrite {
    /// Whether the caller still owns this generation's terminal side effects
    /// (its request-log update and its webhook). True for everything except
    /// losing the race to another observer.
    pub fn owns_outcome(self) -> bool {
        !matches!(self, GenerationWrite::AlreadyTerminal)
    }
}

/// The one rule every write to a generation's `metadata` follows: a SHALLOW
/// merge. Each top-level key in `patch` replaces the existing key whole (a
/// nested object is replaced, not merged); a `null` deletes the key; keys the
/// patch does not name are kept.
///
/// The row carries the request, its source lineage, stage claims, stage
/// context, the promised formats and the delivered assets, each written by a
/// different step. Replacing the whole column, as writes used to, let each
/// step erase what the others had recorded.
pub fn merge_metadata(existing: Option<&serde_json::Value>, patch: &serde_json::Value) -> serde_json::Value {
    let mut out = match existing {
        Some(serde_json::Value::Object(m)) => m.clone(),
        _ => serde_json::Map::new(),
    };
    if let serde_json::Value::Object(p) = patch {
        for (k, v) in p {
            if v.is_null() {
                out.remove(k);
            } else {
                out.insert(k.clone(), v.clone());
            }
        }
    }
    serde_json::Value::Object(out)
}

/// What `claim_generation_stage` records under `metadata.stage_claims.<stage>`,
/// and `lease_generation_work` under `metadata.leases.<work>`. `at` is the
/// database's clock ([`GenerationStore::clock_now`]), never a replica's own:
/// every replica judges the record on that one clock.
pub fn stage_claim_record(claimant: &str, at: chrono::DateTime<chrono::Utc>) -> serde_json::Value {
    serde_json::json!({ "by": claimant, "at": at.to_rfc3339() })
}

/// Whether `claimant` may take the lease on `work` that `meta` records: none is
/// recorded, it is `claimant`'s own, or it is at least `ttl` old at `now`, the
/// database's clock (its holder died or stalled). A record that cannot be
/// read counts as lapsed.
pub fn lease_is_free(meta: Option<&serde_json::Value>, work: &str, claimant: &str, ttl: chrono::Duration, now: chrono::DateTime<chrono::Utc>) -> bool {
    let Some(lease) = meta.and_then(|m| m.get("leases")).and_then(|l| l.get(work)) else {
        return true;
    };
    if lease.get("by").and_then(|b| b.as_str()) == Some(claimant) {
        return true;
    }
    match lease.get("at").and_then(|a| a.as_str()).and_then(|a| chrono::DateTime::parse_from_rfc3339(a).ok()) {
        Some(at) => now.signed_duration_since(at) >= ttl,
        None => true,
    }
}

/// `meta`'s `leases` with `work` taken by `claimant` at `now`, the database's
/// clock (`Some`), or released (`None`), as the patch to merge:
/// `{"leases": …}`, or `{"leases": null}` when no lease is left.
pub fn leases_patch(meta: Option<&serde_json::Value>, work: &str, claimant: Option<&str>, now: chrono::DateTime<chrono::Utc>) -> serde_json::Value {
    let mut leases = meta
        .and_then(|m| m.get("leases"))
        .filter(|l| l.is_object())
        .cloned()
        .unwrap_or_else(|| serde_json::json!({}));
    let map = leases.as_object_mut().expect("an object");
    match claimant {
        Some(c) => {
            map.insert(work.to_string(), stage_claim_record(c, now));
        }
        None => {
            map.remove(work);
        }
    }
    if map.is_empty() {
        serde_json::json!({ "leases": null })
    } else {
        serde_json::json!({ "leases": leases })
    }
}
