/// What narrows a list of generations. A `None` narrows nothing, and `from` and
/// `to` are themselves in it.
#[derive(Debug, Clone, Copy, Default)]
pub struct GenerationFilter<'a> {
    /// Only what this person made: signed in, or with an API key they own.
    pub made_by: Option<&'a str>,
    pub status: Option<&'a str>,
    pub media_type: Option<&'a str>,
    pub model: Option<&'a str>,
    pub key_id: Option<&'a str>,
    /// Only what is counted as this person's: made signed in, or with a key that was theirs then.
    pub user_id: Option<&'a str>,
    /// Only what was asked for this end user, as far as the request log still
    /// says so: it is the log that keeps whom a request was for.
    pub end_user: Option<&'a str>,
    /// Only what was asked for with this tag, as far back too.
    pub tag: Option<&'a str>,
    pub from: Option<chrono::DateTime<chrono::Utc>>,
    pub to: Option<chrono::DateTime<chrono::Utc>>,
}

/// What [`GenerationStore::update_generation_if_active`] found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GenerationWrite {
    /// The row was in flight, and is written.
    Written,
    /// The job has ended: its row is left as it is.
    AlreadyTerminal,
    /// There is no such row.
    Missing,
}

/// The one rule every write to a generation's `metadata` follows: a SHALLOW
/// merge. Each top-level key in `patch` replaces the existing key whole (a
/// nested object is replaced, not merged); a `null` deletes the key; keys the
/// patch does not name are kept.
///
/// The row carries the request, its source lineage, the vendor job's context,
/// leases, the promised formats and the delivered assets, each written by a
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

/// What `lease_generation_work` records under `metadata.leases.<work>`. `at` is the
/// database's clock ([`GenerationStore::clock_now`]), never a replica's own:
/// every replica judges the record on that one clock.
pub fn lease_record(claimant: &str, at: chrono::DateTime<chrono::Utc>) -> serde_json::Value {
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
            map.insert(work.to_string(), lease_record(c, now));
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

/// A job as its row is first written ([`DatabaseStore::record_job`]): all that
/// is known at its submit, so nothing that reads the row finds one without who
/// pays for it, what it keeps or how it is polled.
///
/// [`DatabaseStore::record_job`]: super::DatabaseStore::record_job
#[derive(Debug, Clone, Copy)]
pub struct NewJob<'a> {
    pub id: &'a str,
    /// Who it is made by and for, and its tags: its key, the person signed in
    /// or the key's owner, and their customer.
    pub attributed: &'a crate::management::types::Attribution,
    pub model: &'a str,
    pub provider: &'a str,
    pub media_type: &'a str,
    pub provider_job_id: Option<&'a str>,
    pub cost_usd: f64,
    /// `None` is the default org, as `app_id`'s is the default app.
    pub org_id: Option<&'a str>,
    pub app_id: Option<&'a str>,
    pub metadata: &'a serde_json::Value,
    pub start: JobStart<'a>,
}

impl<'a> NewJob<'a> {
    /// The row of its submit in the request log.
    pub(crate) fn logged(&self, latency_ms: i64, metadata: Option<&'a serde_json::Value>) -> super::LoggedRequest<'a> {
        super::LoggedRequest {
            id: self.id,
            model: self.model,
            provider: self.provider,
            status: "pending",
            media_type: self.media_type,
            cost_usd: self.cost_usd,
            latency_ms,
            error: None,
            metadata,
            org_id: self.org_id,
            app_id: self.app_id,
            attributed: Some(self.attributed),
            cache_hit: false,
        }
    }
}

/// How a [`NewJob`] starts.
#[derive(Debug, Clone, Copy)]
pub enum JobStart<'a> {
    /// The vendor has it: `pending`, with a request-log row of the same id and
    /// price written in the same transaction. `metadata` is the caller's own.
    Submitted { latency_ms: i64, metadata: Option<&'a serde_json::Value> },
    /// Its request has the result already (a synchronous image): `completed`
    /// from the start. That request writes its own log row.
    Completed { result_url: Option<&'a str> },
}

/// How a job ends ([`DatabaseStore::end_job`]).
///
/// [`DatabaseStore::end_job`]: super::DatabaseStore::end_job
#[derive(Debug, Clone, Copy)]
pub struct JobEnd<'a> {
    /// `completed`, `failed` or `cancelled`.
    pub status: crate::types::GenerationStatus,
    /// `None` leaves the row's.
    pub progress: Option<i32>,
    pub result_url: Option<&'a str>,
    /// Why it has no result: its words go on the row and its log. A refund
    /// gives the price back to what the gateway's operator lets the job's org
    /// use only where its vendor made nothing, by its own word
    /// (`management::enforce::owed_back`). It may bill the gateway otherwise, a
    /// job without a failure (a cancelled one) included.
    pub failure: Option<&'a crate::providers::Failure>,
    /// Merged into the row's metadata ([`merge_metadata`]).
    pub metadata: Option<&'a serde_json::Value>,
    /// Leave the job in flight while another observer is at this work.
    pub yields_to: Option<LeasedWork<'a>>,
}

impl<'a> JobEnd<'a> {
    /// The words of its failure, for its row and its log.
    pub fn error(&self) -> Option<&'a str> {
        self.failure.map(|failure| &**failure)
    }

    /// What its vendor made of it, and bills.
    pub fn made(&self) -> crate::providers::Made {
        self.failure.map(crate::providers::Failure::made).unwrap_or_default()
    }
}

/// The active rows a poller's claim leaves where they are
/// ([`DatabaseStore::claim_active_generations`]).
///
/// [`DatabaseStore::claim_active_generations`]: super::DatabaseStore::claim_active_generations
#[derive(Debug, Clone, Default)]
pub struct PassOver {
    /// By their ids: those the claimant has in hand, or leaves to the others.
    pub ids: Vec<String>,
    /// Every row of these providers.
    pub providers: Vec<String>,
}

/// Work on a job that one observer at a time holds a lease on, as `claimant`
/// asks for it ([`lease_is_free`]).
#[derive(Debug, Clone, Copy)]
pub struct LeasedWork<'a> {
    pub work: &'a str,
    pub claimant: &'a str,
    pub ttl: chrono::Duration,
}

/// What [`DatabaseStore::end_job`] found.
///
/// [`DatabaseStore::end_job`]: super::DatabaseStore::end_job
#[derive(Debug, Clone)]
pub enum JobEnded {
    /// This call ended the job: its row as the end left it, and what went back
    /// to its key and its budgets.
    Here { row: Box<crate::types::Generation>, refunded_usd: f64 },
    /// Another observer had ended it: its row. Nothing was written.
    Before(Box<crate::types::Generation>),
    /// Another observer is at the work this end yields to. Nothing was written.
    Busy,
    /// It has no row: its org or app was deleted.
    Missing,
}
