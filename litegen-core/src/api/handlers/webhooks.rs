use super::*;
use crate::api::audit::audit;
use crate::api::errors::{error, retry_later};

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct WebhookTestResult {
    pub delivered: bool,
    pub status_code: Option<u16>,
    pub error: Option<String>,
}

/// POST /v1/keys/{id}/test-webhook — Fire one synthetic webhook and return the result.
/// Live: `curl -X POST http://localhost:4000/v1/keys/{id}/test-webhook -H "Authorization: Bearer sk_live_..."`
#[utoipa::path(
    post,
    path = "/v1/keys/{id}/test-webhook",
    params(("id" = Uuid, Path, description = "API key ID")),
    responses(
        (status = 200, description = "Delivery result (delivered=false if the endpoint rejected it)", body = WebhookTestResult),
        (status = 400, description = "`no_webhook_configured`: the key has no webhook_url; or `invalid_webhook_url`: one the key may not use any more (its owner was demoted or left)", body = ErrorResponse),
        (status = 403, description = "`forbidden_permission`: not a key the caller may test. `no_active_org`: the caller acts in no organization", body = ErrorResponse),
        (status = 404, description = "`key_not_found`", body = ErrorResponse),
    ),
    tag = "Admin"
)]
pub async fn test_webhook(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
    ApiPath(id): ApiPath<Uuid>,
) -> impl IntoResponse {
    // Tenant scope: require an org; a key in another org (or absent) → 404. This
    // must run before any webhook work so org A cannot trigger org B's webhook or
    // probe key existence.
    let ctx_org = match key_ctx.as_ref().and_then(|c| c.org_id.as_deref()) {
        Some(o) => o,
        None => return no_active_org_response(),
    };
    let key = match state.db.get_api_key(&id).await {
        Ok(Some(k)) if k.org_id.as_deref() == Some(ctx_org) => k,
        Ok(_) => return super::keys::key_not_found(),
        Err(e) => {
            return internal_error_response("Failed to fetch key for test-webhook", &e);
        }
    };

    // Firing a webhook is a write-ish action on the key: gate session users.
    if let Err(resp) = authorize_key_for_session(
        key_ctx.as_ref(), &key,
        crate::auth::permissions::Permission::KeyTestWebhookAny,
        crate::auth::permissions::Permission::KeyTestWebhookOwn,
    ) {
        return resp;
    }

    let webhook_url = match key.webhook_url.as_deref().filter(|u| !u.is_empty()) {
        Some(u) => u.to_string(),
        None => return no_webhook_configured(),
    };

    // SSRF guard: re-validate at dispatch time, for the key's owner now, so a
    // key whose webhook_url predates this check, a demoted or departed
    // owner's key, or a host that now resolves to an internal address can't
    // turn this endpoint into an SSRF oracle (SEC-STWEBHOOK).
    let inside = match validate_tenant_webhook_url(&state, &webhook_url, key.owner_user_id.as_deref()).await {
        Ok(inside) => inside,
        Err(resp) => return resp,
    };

    let now = chrono::Utc::now();
    let synthetic = crate::types::Generation {
        id: format!("webhook-test-{}", Uuid::new_v4()),
        key_id: Some(key.id),
        model: "test/webhook".into(),
        provider: "test".into(),
        media_type: "video".into(),
        status: crate::types::GenerationStatus::Completed,
        progress: 100,
        provider_job_id: None,
        result_url: Some("https://example.com/test.mp4".into()),
        error_message: None,
        cost_usd: 0.0,
        created_at: now,
        completed_at: Some(now),
        metadata: None,
        org_id: key.org_id.clone(),
        app_id: key.app_id.clone(),
        files_kept_until: None,
        files_deleted_at: None,
        files_deleted_reason: None,
        files_left: None,
        left_out: Vec::new(),
    };

    // Don't follow redirects: a public webhook host must not be able to 3xx the
    // request into an internal target. In hosted mode, connect only to public
    // addresses too, like every webhook dispatch, and so does any key whose
    // webhook may not reach the deployment's network.
    let client = if inside { crate::proxy::webhook::webhook_client(state.mode) } else { crate::util::ssrf::public_only_client() };
    // Signed as a job's webhook is, with the key's secret, so a receiver
    // that checks signatures accepts the test too.
    let result = crate::proxy::webhook::dispatch_webhook_once(&client, &webhook_url, Some(key.key_hash.as_str()), &synthetic).await;
    audit(&state, key_ctx.as_ref(), None, "key.test_webhook", "api_key", &id.to_string(), None);
    match result {
        Ok(resp) => {
            let status = resp.status().as_u16();
            let delivered = resp.status().is_success();
            (StatusCode::OK, Json(WebhookTestResult {
                delivered,
                status_code: Some(status),
                error: None,
            })).into_response()
        }
        Err(e) => {
            (StatusCode::OK, Json(WebhookTestResult {
                delivered: false,
                status_code: None,
                error: Some(crate::util::http_clients::cause(e)),
            })).into_response()
        }
    }
}

/// 400 `no_webhook_configured`: the key has no webhook_url.
fn no_webhook_configured() -> axum::response::Response {
    error(StatusCode::BAD_REQUEST, "no_webhook_configured", "This key has no webhook_url configured")
}

// ─── Key webhook deliveries, sent again ──────────────────────────────────────

/// How soon one delivery may be redelivered again: each redeliver is a POST
/// to the key's receiver.
pub const REDELIVER_COOLDOWN: chrono::Duration = chrono::Duration::seconds(60);

/// A key's webhook delivery: one terminal webhook of a job, sent until an
/// attempt is answered 2xx or its retries run out (docs/management-api.md,
/// "Key webhooks").
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct WebhookDeliveryState {
    /// `whd-` and a UUID: the `X-Litegen-Delivery-Id` of every attempt.
    pub delivery_id: String,
    /// The job whose webhook this is.
    pub generation_id: String,
    pub status: WebhookDeliveryStatus,
    /// The attempts sent in the current series; a redeliver starts a new
    /// series at 0.
    pub attempts: i32,
    /// When the next attempt is due, while `pending`.
    pub next_attempt_at: chrono::DateTime<chrono::Utc>,
    /// The latest attempt's HTTP status, when it got an answer.
    pub last_status_code: Option<i32>,
    /// Why the latest attempt failed, or why the delivery can't be sent.
    pub last_error: Option<String>,
    pub created_at: chrono::DateTime<chrono::Utc>,
    /// When it ended (`delivered` or `failed`).
    pub finished_at: Option<chrono::DateTime<chrono::Utc>>,
    /// When it was last redelivered.
    pub redelivered_at: Option<chrono::DateTime<chrono::Utc>>,
}

/// Where a webhook delivery stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum WebhookDeliveryStatus {
    /// An attempt is to come.
    Pending,
    /// An attempt was answered 2xx.
    Delivered,
    /// It ended without a 2xx: a 410 Gone, its last attempt failed, or it
    /// can't be sent.
    Failed,
}

impl WebhookDeliveryState {
    fn of(r: crate::db::OutboxRecord) -> Self {
        let status = match r.status.as_str() {
            "pending" => WebhookDeliveryStatus::Pending,
            "delivered" => WebhookDeliveryStatus::Delivered,
            _ => WebhookDeliveryStatus::Failed,
        };
        Self {
            delivery_id: r.id,
            generation_id: r.generation_id,
            status,
            attempts: r.attempts,
            next_attempt_at: r.next_attempt_at,
            last_status_code: r.last_status_code,
            last_error: r.last_error,
            created_at: r.created_at,
            finished_at: r.finished_at,
            redelivered_at: r.redelivered_at,
        }
    }
}

/// POST /v1/keys/{id}/webhook-deliveries/{delivery_id}/redeliver — Send one of the key's webhook deliveries again.
/// Live: `curl -X POST http://localhost:4000/v1/keys/{id}/webhook-deliveries/{delivery_id}/redeliver -H "Authorization: Bearer sk_live_..."`
#[utoipa::path(
    post,
    path = "/v1/keys/{id}/webhook-deliveries/{delivery_id}/redeliver",
    params(
        ("id" = Uuid, Path, description = "API key ID"),
        ("delivery_id" = String, Path, description = "The delivery's id, `whd-` and a UUID: `delivery_id` in the list of the key's webhook deliveries"),
    ),
    responses(
        (status = 202, description = "The delivery is due again: a fresh series of attempts under the same delivery id, numbered from 1 again in the list, on the full retry schedule. A replica sends its first attempt within about a second, with the key's webhook_url and the address rules of that moment (checked again at send time, as every attempt is). The body is the delivery's state now.", body = WebhookDeliveryState),
        (status = 400, description = "`no_webhook_configured`: the key has no webhook_url; or `invalid_webhook_url`: one the key may not use any more (its owner was demoted or left)", body = ErrorResponse),
        (status = 403, description = "`forbidden_permission`: the caller may not read this key's deliveries or send its webhook (`key:test_webhook:own` for one's own key, `key:test_webhook:any`). `no_active_org`: the caller acts in no organization", body = ErrorResponse),
        (status = 404, description = "Key not found, or the key has no delivery with that id (a finished delivery is kept for good, or `webhooks.log_retention_days` once that is set)", body = ErrorResponse),
        (status = 409, description = "`delivery_pending`: the delivery is still being sent; its next attempt is due at `next_attempt_at`", body = ErrorResponse),
        (status = 429, description = "`redeliver_too_soon`: the delivery was redelivered less than a minute ago (`Retry-After` is set)", body = ErrorResponse),
    ),
    tag = "Admin"
)]
pub async fn redeliver_webhook_delivery(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
    ApiPath((id, delivery_id)): ApiPath<(Uuid, String)>,
) -> impl IntoResponse {
    use crate::auth::permissions::Permission;
    // Tenant scope: require an org; a key in another org (or absent) → 404.
    let ctx_org = match key_ctx.as_ref().and_then(|c| c.org_id.as_deref()) {
        Some(o) => o,
        None => return no_active_org_response(),
    };
    let key = match state.db.get_api_key(&id).await {
        Ok(Some(k)) if k.org_id.as_deref() == Some(ctx_org) => k,
        Ok(_) => return super::keys::key_not_found(),
        Err(e) => return internal_error_response("Failed to fetch key for a redeliver", &e),
    };
    // Whoever may read the key's deliveries and send its webhook (test it):
    // an Owner's or Admin's session for any key of the org, a Member's for
    // their own. Bearer keys are held to the admin scope by the route group.
    let gates = [(Permission::KeyReadAny, Permission::KeyReadOwn), (Permission::KeyTestWebhookAny, Permission::KeyTestWebhookOwn)];
    for (any, own) in gates {
        if let Err(resp) = authorize_key_for_session(key_ctx.as_ref(), &key, any, own) {
            return resp;
        }
    }
    // Where it may go now, as test-webhook checks it; each attempt checks
    // again when it is sent (SEC-STWEBHOOK).
    let Some(webhook_url) = key.webhook_url.as_deref().filter(|u| !u.is_empty()) else {
        return no_webhook_configured();
    };
    if let Err(resp) = validate_tenant_webhook_url(&state, webhook_url, key.owner_user_id.as_deref()).await {
        return resp;
    }
    match state.db.redeliver_webhook_delivery(&id.to_string(), &delivery_id, REDELIVER_COOLDOWN).await {
        Ok(crate::db::Redelivery::Redelivered(record)) => {
            let what = serde_json::json!({ "delivery_id": record.id, "generation_id": record.generation_id });
            audit(&state, key_ctx.as_ref(), None, "key.webhook_redeliver", "api_key", &id.to_string(), Some(what));
            (StatusCode::ACCEPTED, Json(WebhookDeliveryState::of(record))).into_response()
        }
        Ok(crate::db::Redelivery::Pending(record)) => {
            let message = format!("This delivery is still being sent: its next attempt is due at {}", record.next_attempt_at.to_rfc3339());
            error(StatusCode::CONFLICT, "delivery_pending", &message)
        }
        Ok(crate::db::Redelivery::TooSoon { retry_at, .. }) => {
            // The wait is judged on the database's clock, as the cooldown was.
            let now = state.db.clock_now().await.unwrap_or_else(|_| chrono::Utc::now());
            let seconds = ((retry_at - now).num_milliseconds().max(0) + 999) / 1000;
            let seconds = seconds.max(1).unsigned_abs();
            let message = format!("This delivery was redelivered less than a minute ago; ask again in {seconds} s");
            retry_later(StatusCode::TOO_MANY_REQUESTS, "redeliver_too_soon", &message, seconds)
        }
        Ok(crate::db::Redelivery::NotFound) => error(StatusCode::NOT_FOUND, "delivery_not_found", "Delivery not found"),
        Err(e) => internal_error_response("Failed to redeliver a webhook delivery", &e),
    }
}

/// What `reader` sees in place of a payload (SEC-WHDELIV) that was `sent` about
/// the generation `row`, as it is stored now; `None` for the payload itself. A
/// payload is the generation as presented to the key the webhook went to, working
/// links included. Read from inside the app's owner scope for that generation, or
/// for an app whose files are `public`, it is the webhook exactly as sent
/// (the bytes its signature covered; for an outbox delivery, those of its
/// latest attempt, which every attempt's row shows). Anyone else gets the generation as it
/// is stored now, presented for them as `GET /v1/generations/{id}` presents
/// it (no working link to its files), or `{}` once it is gone, and where that
/// route would not find it for them: a key of another app ([`may_know_by`]). A presented
/// payload is never presented again: its links would match no stored file. What
/// each app says of its files is read once for all that share `known`.
async fn in_place_of_a_payload(
    presenting: &crate::access::present::Presenting,
    known: &mut crate::access::present::PresenterCache,
    reader: Option<&KeyContext>,
    row: Option<crate::types::Generation>,
    sent: &str,
) -> Option<String> {
    // Whose files they are: the stored row's, else the payload's own.
    let owner = match &row {
        Some(row) => Some(FileOwner::of(row)),
        None => serde_json::from_str::<crate::types::Generation>(sent).ok().map(|sent| FileOwner::of(&sent)),
    };
    let gone = || "{}".to_string();
    let Some(owner) = owner else { return Some(gone()) };
    let policy = presenting.policy_cached(owner.app_id.as_deref(), known).await;
    if !reader.is_some_and(|ctx| may_know_by(ctx, &owner, policy.owner_scope)) {
        return Some(gone());
    }
    if policy.mode == crate::access::AccessMode::Public || crate::access::present::in_owner_scope(policy.owner_scope, reader, &owner) {
        return None;
    }
    let Some(mut row) = row else { return Some(gone()) };
    presenting.presenter_cached(&owner, crate::access::present::Viewer::Caller(reader), known).await.present_row(&mut row).await;
    Some(serde_json::to_string(&row).unwrap_or_else(|_| gone()))
}

/// A page of deliveries as `reader` may see it ([`in_place_of_a_payload`]).
async fn deliveries_for_reader(
    state: &AppState,
    reader: Option<&KeyContext>,
    mut deliveries: Vec<crate::types::WebhookDelivery>,
) -> Vec<crate::types::WebhookDelivery> {
    // Per generation: `None` keeps the payload as sent, `Some` replaces it.
    let mut shown: std::collections::HashMap<String, Option<String>> = std::collections::HashMap::new();
    let named: std::collections::BTreeSet<String> = deliveries.iter().map(|d| d.generation_id.clone()).collect();
    let rows = state.db.listed_generations(&Vec::from_iter(named)).await.unwrap_or_else(|e| {
        tracing::warn!(error = %e, "could not read the generations of a page of deliveries; their payloads are withheld");
        Vec::new()
    });
    let mut rows: std::collections::HashMap<String, crate::db::GenerationText> = rows.into_iter().map(|row| (row.id().to_string(), row)).collect();
    let mut room = crate::db::listed::MOST_OF_A_PAGE;
    let (presenting, mut known) = (crate::access::present::Presenting::of(state), crate::access::present::PresenterCache::default());
    for d in deliveries.iter_mut() {
        if !shown.contains_key(&d.generation_id) {
            let row = rows.remove(&d.generation_id).map(crate::db::GenerationText::read);
            let verdict = in_place_of_a_payload(&presenting, &mut known, reader, row, &d.payload_json).await;
            shown.insert(d.generation_id.clone(), verdict);
        }
        if let Some(Some(replacement)) = shown.get(&d.generation_id) {
            d.left_out.retain(|field| field != "payload_json");
            if replacement.len() <= room.min(crate::db::listed::MOST_LISTED) {
                room -= replacement.len();
                d.payload_json = replacement.clone();
            } else {
                d.payload_json.clear();
                d.left_out.push("payload_json".to_string());
            }
        }
    }
    deliveries
}

/// Whether the caller may read the deliveries of key `id`, or the answer to send
/// instead: 404 for one that isn't there, or is in another org.
async fn may_read_deliveries(state: &AppState, key_ctx: Option<&KeyContext>, id: &Uuid) -> Result<(), axum::response::Response> {
    let Some(ctx_org) = key_ctx.and_then(|c| c.org_id.as_deref()) else { return Err(no_active_org_response()) };
    let key = match state.db.get_api_key(id).await {
        Ok(Some(k)) if k.org_id.as_deref() == Some(ctx_org) => k,
        Ok(_) => return Err(super::keys::key_not_found()),
        Err(e) => return Err(internal_error_response("Failed to read webhook deliveries", &e)),
    };
    // Delivery history includes payloads and responses: gated as reading the key is.
    let (any, own) = (crate::auth::permissions::Permission::KeyReadAny, crate::auth::permissions::Permission::KeyReadOwn);
    authorize_key_for_session(key_ctx, &key, any, own)
}

/// GET /v1/keys/{id}/webhook-deliveries — List webhook deliveries for a key (admin scope).
/// Live: `curl http://localhost:4000/v1/keys/{id}/webhook-deliveries -H "Authorization: Bearer sk_live_..."`
#[utoipa::path(
    get,
    path = "/v1/keys/{id}/webhook-deliveries",
    params(("id" = Uuid, Path, description = "API key ID"), crate::api::pagination::PageQuery),
    responses(
        (status = 200, description = "Paginated webhook delivery attempts, newest first; `delivery_id` names each attempt's delivery. The payload is kept once per delivery, so every attempt of one delivery shows the payload of its latest attempt (each attempt is built when it is sent, its signed links fresh). That `payload_json` is the webhook as sent when the reader is inside the app's owner scope for its generation (or the app's files are `public`); for any other reader it is the generation as stored now, presented for that reader, or `{}` once it is gone, and to a key of an application that isn't the generation's. A text over 16 KiB isn't in the list: its row says so in `left_out`, and `GET /v1/keys/{id}/webhook-deliveries/{attempt_id}` has it.", body = PaginatedResponse<crate::types::WebhookDelivery>),
        (status = 403, description = "`forbidden_permission`: not a key the caller may read. `no_active_org`: the caller acts in no organization", body = ErrorResponse),
        (status = 404, description = "Key not found", body = ErrorResponse),
    ),
    tag = "Admin"
)]
pub async fn list_webhook_deliveries(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
    ApiPath(id): ApiPath<Uuid>,
    ApiQuery(page): ApiQuery<crate::api::pagination::PageQuery>,
) -> impl IntoResponse {
    if let Err(resp) = may_read_deliveries(&state, key_ctx.as_ref(), &id).await {
        return resp;
    }
    let key_id_str = id.to_string();
    let (page, per_page) = page.page();
    match state.db.list_webhook_deliveries(&key_id_str, page, per_page).await {
        Ok((deliveries, total)) => {
            let deliveries = deliveries_for_reader(&state, key_ctx.as_ref(), deliveries).await;
            crate::api::pagination::page_of(deliveries, total as u64, page, per_page)
        }
        Err(e) => {
            internal_error_response("Failed to list webhook deliveries", &e)
        }
    }
}

/// GET /v1/keys/{id}/webhook-deliveries/{attempt_id} — One attempt of a webhook
/// delivery, all of it, for whoever may list the key's deliveries. What was sent
/// is kept nowhere else: `GET /v1/generations/{id}` has the generation as it is
/// now.
#[utoipa::path(
    get,
    path = "/v1/keys/{id}/webhook-deliveries/{attempt_id}",
    params(
        ("id" = Uuid, Path, description = "API key ID"),
        ("attempt_id" = String, Path, description = "The attempt's own id, `wh-` and a UUID: `id` in the list of the key's webhook deliveries"),
    ),
    responses(
        (status = 200, description = "The attempt, with what was sent and what came back, however large. `payload_json` is as in the list: the webhook as sent for a reader inside the app's owner scope for its generation (or where the app's files are `public`); for any other, the generation as stored now, presented for that reader, or `{}` once it is gone, and to a key of an application that isn't the generation's.", body = crate::types::WebhookDelivery),
        (status = 403, description = "`forbidden_permission`: not a key the caller may read. `no_active_org`: the caller acts in no organization", body = ErrorResponse),
        (status = 404, description = "`key_not_found`. `delivery_not_found`: the key has no attempt with that id (they are kept for good, or `webhooks.log_retention_days` once that is set)", body = ErrorResponse),
    ),
    tag = "Admin"
)]
pub async fn get_webhook_delivery(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
    ApiPath((id, attempt_id)): ApiPath<(Uuid, String)>,
) -> axum::response::Response {
    if let Err(resp) = may_read_deliveries(&state, key_ctx.as_ref(), &id).await {
        return resp;
    }
    let mut attempt = match state.db.webhook_delivery(&id.to_string(), &attempt_id).await {
        Ok(Some(attempt)) => attempt,
        Ok(None) => return error(StatusCode::NOT_FOUND, "delivery_not_found", "Delivery not found"),
        Err(e) => return internal_error_response("Failed to get a webhook delivery", &e),
    };
    let row = state.db.get_generation(&attempt.generation_id).await.unwrap_or_else(|e| {
        tracing::warn!(error = %e, "could not read the generation of a delivery; its payload is withheld");
        None
    });
    let (presenting, mut known) = (crate::access::present::Presenting::of(&state), Default::default());
    if let Some(instead) = in_place_of_a_payload(&presenting, &mut known, key_ctx.as_ref(), row, &attempt.payload_json).await {
        attempt.payload_json = instead;
    }
    Json(attempt).into_response()
}
