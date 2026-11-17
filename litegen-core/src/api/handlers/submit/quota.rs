use super::*;

/// 402 returned when a pre-dispatch quota reservation would exceed the key's cap.
fn quota_exceeded_response() -> axum::response::Response {
    (
        StatusCode::PAYMENT_REQUIRED,
        Json(serde_json::json!({
            "error": { "message": "quota exceeded", "type": "quota_exceeded", "code": "quota_exceeded" }
        })),
    ).into_response()
}

/// Atomically reserve `estimate` of quota against `key_id` BEFORE dispatching a
/// billable generation. This — not the stale pre-flight read in the auth
/// middleware — is what actually caps spend: a single oversized request or a
/// burst of concurrent requests cannot slip past because the check-and-increment
/// is one atomic UPDATE. Returns the [`QuotaHold`] to settle once with
/// [`settle_quota`] (holding nothing when there is no DB key or nothing to
/// charge), or an `Err(response)` (402 over-quota, 503 on DB error) the caller
/// must return without dispatching.
pub(in crate::api::handlers) async fn reserve_quota(
    state: &AppState,
    key_id: Option<uuid::Uuid>,
    estimate: f64,
) -> Result<QuotaHold, axum::response::Response> {
    let nothing = QuotaHold { key_id, reserved: 0.0, release_to: None, record: None };
    let Some(id) = key_id else { return Ok(nothing) };
    if estimate <= 0.0 {
        return Ok(nothing);
    }
    use crate::management::reservations::{reserve_on_key, Reserved};
    match reserve_on_key(&*state.db, &id, estimate).await {
        Ok(Reserved::Held(record)) => Ok(QuotaHold { key_id, reserved: estimate, release_to: Some(state.db.clone()), record }),
        Ok(Reserved::Refused) => Err(quota_exceeded_response()),
        Err(e) => {
            tracing::error!(error = %e, key_id = %id, "quota reservation failed");
            Err((
                StatusCode::SERVICE_UNAVAILABLE,
                [("retry-after", "1")],
                Json(error_response("temporarily unable to authorize request", 503)),
            ).into_response())
        }
    }
}

/// A key's quota reservation from [`reserve_quota`]: the key it was taken
/// from, and how much. Settle it once, with [`settle_quota`]; a hold dropped
/// unsettled (its handler panicked) gives the reservation back by itself.
pub(crate) struct QuotaHold {
    key_id: Option<uuid::Uuid>,
    reserved: f64,
    release_to: Option<Arc<dyn crate::db::DatabaseStore>>,
    /// The reservation's record (migration 030), renewed while this holds it.
    record: Option<crate::management::reservations::Live>,
}

impl Drop for QuotaHold {
    /// Gives back what was reserved and never settled, as
    /// `settle_quota(.., 0.0)` would, in a task of its own (a drop cannot
    /// await): nothing else ever lowers a key's `tokens_used`.
    fn drop(&mut self) {
        let (Some(key_id), Some(db)) = (self.key_id, self.release_to.take()) else { return };
        let reserved = std::mem::take(&mut self.reserved);
        let record = self.record.take();
        if reserved <= 0.0 {
            return;
        }
        // Tracked, so a stop lets it finish (src/shutdown.rs).
        let release = async move {
            crate::management::reservations::give_back_on_key(&*db, record, &key_id, reserved).await;
        };
        if crate::shutdown::try_spawn_tracked(release).is_none() {
            tracing::warn!(key_id = %key_id, reserved, "a dropped quota reservation could not be given back outside a runtime; a sweep gives it back once its lease lapses");
        }
    }
}

/// Settle a prior [`reserve_quota`] hold once the generation resolves: adjust the
/// held amount to the `actual` cost. A negative delta refunds the
/// difference; `actual == 0.0` releases the whole hold (used when generation
/// fails so a failed request is never billed).
pub(in crate::api::handlers) async fn settle_quota(state: &AppState, mut hold: QuotaHold, actual: f64) {
    let reserved = std::mem::take(&mut hold.reserved);
    hold.release_to = None;
    let record = hold.record.take();
    let Some(key_id) = hold.key_id else { return };
    crate::management::reservations::settle_on_key(&state.db, record, &key_id, reserved, actual).await;
}

#[cfg(test)]
mod quota_hold_tests {
    use super::*;
    use crate::db::sqlite::SqliteDatabase;
    use crate::db::DatabaseStore;

    async fn tokens_used(db: &SqliteDatabase, key: &uuid::Uuid) -> f64 {
        db.get_api_key(key).await.unwrap().unwrap().tokens_used
    }

    /// E12: a key's quota reservation dropped unsettled (a billed handler
    /// that panicked) is given back, as `settle_quota(.., 0.0)` would. It
    /// used to stay held for good: nothing ever lowers `tokens_used` again.
    #[tokio::test]
    async fn an_unsettled_quota_hold_is_given_back_when_dropped() {
        let db = Arc::new(SqliteDatabase::connect("sqlite::memory:").await.unwrap());
        let key = db.create_api_key("e12", "e12-hash", "lg-e12", Some(10.0), None, "generate", None).await.unwrap();
        let state = crate::api::handlers::tests::tenant_scoping_tests::build_state(db.clone(), crate::config::Mode::SingleTenant, None).await;
        let hold = reserve_quota(&state, Some(key.id), 0.5).await.ok().unwrap();
        assert_eq!(tokens_used(&db, &key.id).await, 0.5, "the estimate is reserved");
        drop(hold);
        // The release is a task the drop spawns.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        let mut left = tokens_used(&db, &key.id).await;
        while left != 0.0 && std::time::Instant::now() < deadline {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            left = tokens_used(&db, &key.id).await;
        }
        assert_eq!(left, 0.0, "a quota hold dropped unsettled left {left} USD reserved on the key");
    }

    /// A settled hold's charge stands when it is dropped.
    #[tokio::test]
    async fn a_settled_quota_hold_keeps_its_charge() {
        let db = Arc::new(SqliteDatabase::connect("sqlite::memory:").await.unwrap());
        let key = db.create_api_key("e12", "e12-hash", "lg-e12", Some(10.0), None, "generate", None).await.unwrap();
        let state = crate::api::handlers::tests::tenant_scoping_tests::build_state(db.clone(), crate::config::Mode::SingleTenant, None).await;
        let hold = reserve_quota(&state, Some(key.id), 0.5).await.ok().unwrap();
        settle_quota(&state, hold, 0.3).await;
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        assert!((tokens_used(&db, &key.id).await - 0.3).abs() < 1e-9, "the settled charge stands");
    }

    /// Crash safety (migration 030): a key's quota reservation whose process
    /// died (its hold never dropped, never settled) is given back by the
    /// sweep once its lease lapsed, once, though two replicas sweep at once.
    /// It used to stay on `tokens_used` for good. The key starts at 1.0 used,
    /// so a reservation given back twice would show.
    #[tokio::test]
    async fn a_quota_hold_whose_process_died_is_given_back_once_by_the_sweep() {
        let db = Arc::new(SqliteDatabase::connect("sqlite::memory:").await.unwrap());
        let key = db.create_api_key("crash", "crash-hash", "lg-crash", Some(10.0), None, "generate", None).await.unwrap();
        db.atomic_charge_tokens(&key.id, 1.0).await.unwrap();
        let state = crate::api::handlers::tests::tenant_scoping_tests::build_state(db.clone(), crate::config::Mode::SingleTenant, None).await;
        let hold = reserve_quota(&state, Some(key.id), 0.5).await.ok().unwrap();
        assert!((tokens_used(&db, &key.id).await - 1.5).abs() < 1e-9, "the estimate is reserved");
        // The process died: no drop runs, nothing settles. Two minutes on,
        // the lease has lapsed.
        std::mem::forget(hold);
        crate::management::reservations_tests::lapse_every_reservation(&db).await;
        let sweep = crate::management::reservations::sweep_lapsed;
        let _ = tokio::join!(sweep(&*db), sweep(&*db));
        let left = tokens_used(&db, &key.id).await;
        assert!((left - 1.0).abs() < 1e-9, "the dead request's reservation: {left} used, 1.0 before it (1.5: never given back, 0.5: given back twice)");
    }
}
