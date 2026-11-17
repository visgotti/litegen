use super::*;

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct WebhookTestResult {
    pub delivered: bool,
    pub status_code: Option<u16>,
    pub error: Option<String>,
}

/// POST /v1/keys/{id}/test-webhook — Fire one synthetic webhook and return the result.
/// Live: `curl -X POST https://app.litegen.ai/api/v1/keys/{id}/test-webhook -H "Authorization: Bearer sk_live_..."`
#[utoipa::path(
    post,
    path = "/v1/keys/{id}/test-webhook",
    params(("id" = Uuid, Path, description = "API key ID")),
    responses(
        (status = 200, description = "Delivery result (delivered=false if the endpoint rejected it)", body = WebhookTestResult),
        (status = 400, description = "`no_webhook_configured`: the key has no webhook_url; or `invalid_webhook_url`: one the key may not use any more (its owner was demoted or left)", body = ErrorResponse),
        (status = 404, description = "Key not found", body = ErrorResponse),
    ),
    tag = "Admin"
)]
pub async fn test_webhook(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
    Path(id): Path<Uuid>,
) -> impl IntoResponse {
    // Tenant scope: require an org; a key in another org (or absent) → 404. This
    // must run before any webhook work so org A cannot trigger org B's webhook or
    // probe key existence.
    let ctx_org = match key_ctx.as_ref().and_then(|c| c.org_id.as_deref()) {
        Some(o) => o,
        None => return forbidden_no_org(),
    };
    let key = match state.db.get_api_key(&id).await {
        Ok(Some(k)) if k.org_id.as_deref() == Some(ctx_org) => k,
        Ok(_) => return (StatusCode::NOT_FOUND, Json(error_response("Key not found", 404))).into_response(),
        Err(e) => {
            return internal_error_response("Failed to fetch key for test-webhook", &e);
        }
    };

    // Firing a webhook is a write-ish action on the key: gate session users.
    if let Err(resp) = authorize_key_for_session(
        key_ctx.as_ref(), &key,
        crate::auth::permissions::Permission::KeyTestWebhookAny,
        crate::auth::permissions::Permission::KeyTestWebhookOwn,
        "key:test_webhook:own",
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
        files_deleted_at: None,
        files_deleted_reason: None,
    };

    // Don't follow redirects: a public webhook host must not be able to 3xx the
    // request into an internal target. In hosted mode, connect only to public
    // addresses too, like every webhook dispatch, and so does any key whose
    // webhook may not reach the deployment's network.
    let client = if inside { crate::proxy::webhook::webhook_client(state.mode) } else { crate::util::ssrf::public_only_client() };
    // Signed as a job's webhook is, with the key's secret, so a receiver
    // that checks signatures accepts the test too.
    let result = crate::proxy::webhook::dispatch_webhook_once(&client, &webhook_url, Some(key.key_hash.as_str()), &synthetic).await;
    log_audit(state.db.clone(), key_ctx.as_ref(), "key.test_webhook", "api_key", &id.to_string(), None, None);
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
                error: Some(e.to_string()),
            })).into_response()
        }
    }
}

/// 400 `no_webhook_configured`: the key has no webhook_url.
fn no_webhook_configured() -> axum::response::Response {
    (StatusCode::BAD_REQUEST, Json(serde_json::json!({
        "error": {
            "code": "no_webhook_configured",
            "message": "This key has no webhook_url configured",
            "type": "invalid_request_error"
        }
    }))).into_response()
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
/// Live: `curl -X POST https://app.litegen.ai/api/v1/keys/{id}/webhook-deliveries/{delivery_id}/redeliver -H "Authorization: Bearer sk_live_..."`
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
        (status = 403, description = "`forbidden`: the caller may not read this key's deliveries or send its webhook (`key:test_webhook:own` for one's own key, `key:test_webhook:any`)", body = ErrorResponse),
        (status = 404, description = "Key not found, or the key has no delivery with that id (a finished delivery is kept for good, or `webhooks.log_retention_days` once that is set)", body = ErrorResponse),
        (status = 409, description = "`delivery_pending`: the delivery is still being sent; its next attempt is due at `next_attempt_at`", body = ErrorResponse),
        (status = 429, description = "`redeliver_too_soon`: the delivery was redelivered less than a minute ago (`Retry-After` is set)", body = ErrorResponse),
    ),
    tag = "Admin"
)]
pub async fn redeliver_webhook_delivery(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
    Path((id, delivery_id)): Path<(Uuid, String)>,
) -> impl IntoResponse {
    use crate::auth::permissions::Permission;
    // Tenant scope: require an org; a key in another org (or absent) → 404.
    let ctx_org = match key_ctx.as_ref().and_then(|c| c.org_id.as_deref()) {
        Some(o) => o,
        None => return forbidden_no_org(),
    };
    let key = match state.db.get_api_key(&id).await {
        Ok(Some(k)) if k.org_id.as_deref() == Some(ctx_org) => k,
        Ok(_) => return (StatusCode::NOT_FOUND, Json(error_response("Key not found", 404))).into_response(),
        Err(e) => return internal_error_response("Failed to fetch key for a redeliver", &e),
    };
    // Whoever may read the key's deliveries and send its webhook (test it):
    // an Owner's or Admin's session for any key of the org, a Member's for
    // their own. Bearer keys are held to the admin scope by the route group.
    let gates = [
        (Permission::KeyReadAny, Permission::KeyReadOwn, "key:read:own"),
        (Permission::KeyTestWebhookAny, Permission::KeyTestWebhookOwn, "key:test_webhook:own"),
    ];
    for (any, own, label) in gates {
        if let Err(resp) = authorize_key_for_session(key_ctx.as_ref(), &key, any, own, label) {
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
    let refused = |status: StatusCode, code: &str, kind: &str, message: String| {
        (status, Json(serde_json::json!({ "error": { "code": code, "message": message, "type": kind } })))
    };
    match state.db.redeliver_webhook_delivery(&id.to_string(), &delivery_id, REDELIVER_COOLDOWN).await {
        Ok(crate::db::Redelivery::Redelivered(record)) => {
            let what = serde_json::json!({ "delivery_id": record.id, "generation_id": record.generation_id });
            log_audit(state.db.clone(), key_ctx.as_ref(), "key.webhook_redeliver", "api_key", &id.to_string(), None, Some(what));
            (StatusCode::ACCEPTED, Json(WebhookDeliveryState::of(record))).into_response()
        }
        Ok(crate::db::Redelivery::Pending(record)) => refused(
            StatusCode::CONFLICT,
            "delivery_pending",
            "invalid_request_error",
            format!("This delivery is still being sent: its next attempt is due at {}", record.next_attempt_at.to_rfc3339()),
        )
        .into_response(),
        Ok(crate::db::Redelivery::TooSoon { retry_at, .. }) => {
            // The wait is judged on the database's clock, as the cooldown was.
            let now = state.db.clock_now().await.unwrap_or_else(|_| chrono::Utc::now());
            let seconds = ((retry_at - now).num_milliseconds().max(0) + 999) / 1000;
            let seconds = seconds.max(1);
            let message = format!("This delivery was redelivered less than a minute ago; ask again in {seconds} s");
            let mut resp = refused(StatusCode::TOO_MANY_REQUESTS, "redeliver_too_soon", "rate_limit_error", message).into_response();
            resp.headers_mut().insert(axum::http::header::RETRY_AFTER, axum::http::HeaderValue::from(seconds));
            resp
        }
        Ok(crate::db::Redelivery::NotFound) => (StatusCode::NOT_FOUND, Json(error_response("Delivery not found", 404))).into_response(),
        Err(e) => internal_error_response("Failed to redeliver a webhook delivery", &e),
    }
}

/// Each delivery's payload as `reader` may see it (SEC-WHDELIV). A payload is
/// the generation as presented to the key the webhook went to, working links
/// included. Read from inside the app's owner scope for that generation, or
/// for an app whose files are `public`, it is the webhook exactly as sent
/// (the bytes its signature covered; for an outbox delivery, those of its
/// latest attempt, which every attempt's row shows). Anyone else gets the generation as it
/// is stored now, presented for them as `GET /v1/generations/{id}` presents
/// it (no working link to its files), or `{}` once it is gone. A presented
/// payload is never presented again: its links would match no stored file.
async fn deliveries_for_reader(
    state: &AppState,
    reader: Option<&KeyContext>,
    mut deliveries: Vec<crate::types::WebhookDelivery>,
) -> Vec<crate::types::WebhookDelivery> {
    // Per generation: `None` keeps the payload as sent, `Some` replaces it.
    let mut shown: std::collections::HashMap<String, Option<String>> = std::collections::HashMap::new();
    for d in deliveries.iter_mut() {
        if !shown.contains_key(&d.generation_id) {
            let row = state.db.get_generation(&d.generation_id).await.unwrap_or_else(|e| {
                tracing::warn!(generation_id = %d.generation_id, error = %e, "could not read a delivery's generation; its payload is withheld");
                None
            });
            // Whose files they are: the stored row's, else the payload's own.
            let sent: Option<crate::types::Generation> = serde_json::from_str(&d.payload_json).ok();
            let verdict = match row.as_ref().or(sent.as_ref()) {
                None => Some("{}".to_string()),
                Some(owner_of) => {
                    let policy = crate::access::policy_for(state, owner_of.app_id.as_deref()).await;
                    let as_sent = policy.mode == crate::access::AccessMode::Public
                        || crate::access::present::in_owner_scope(policy.owner_scope, reader, &FileOwner::of(owner_of));
                    if as_sent {
                        None
                    } else {
                        Some(match row {
                            Some(mut gen) => {
                                present_rows(state, reader, std::slice::from_mut(&mut gen)).await;
                                serde_json::to_string(&gen).unwrap_or_else(|_| "{}".to_string())
                            }
                            None => "{}".to_string(),
                        })
                    }
                }
            };
            shown.insert(d.generation_id.clone(), verdict);
        }
        if let Some(Some(replacement)) = shown.get(&d.generation_id) {
            d.payload_json = replacement.clone();
        }
    }
    deliveries
}

/// GET /v1/keys/{id}/webhook-deliveries — List webhook deliveries for a key (admin scope).
/// Live: `curl https://app.litegen.ai/api/v1/keys/{id}/webhook-deliveries -H "Authorization: Bearer sk_live_..."`
#[utoipa::path(
    get,
    path = "/v1/keys/{id}/webhook-deliveries",
    params(
        ("id" = Uuid, Path, description = "API key ID"),
        ("page" = Option<u32>, Query, description = "Page number (default 1)"),
        ("per_page" = Option<u32>, Query, description = "Items per page (default 50)"),
    ),
    responses(
        (status = 200, description = "Paginated webhook delivery attempts, newest first; `delivery_id` names each attempt's delivery. The payload is kept once per delivery, so every attempt of one delivery shows the payload of its latest attempt (each attempt is built when it is sent, its signed links fresh). That `payload_json` is the webhook as sent when the reader is inside the app's owner scope for its generation (or the app's files are `public`); for any other reader it is the generation as stored now, presented for that reader, or `{}` once it is gone.", body = PaginatedResponse<crate::types::WebhookDelivery>),
        (status = 404, description = "Key not found", body = ErrorResponse),
    ),
    tag = "Admin"
)]
pub async fn list_webhook_deliveries(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
    Path(id): Path<Uuid>,
    Query(params): Query<PaginationParams>,
) -> impl IntoResponse {
    // Tenant scope: require an org; a key in another org (or absent) → 404.
    let ctx_org = match key_ctx.as_ref().and_then(|c| c.org_id.as_deref()) {
        Some(o) => o,
        None => return forbidden_no_org(),
    };
    let key = match state.db.get_api_key(&id).await {
        Ok(Some(k)) if k.org_id.as_deref() == Some(ctx_org) => k,
        Ok(_) => return (StatusCode::NOT_FOUND, Json(error_response("Key not found", 404))).into_response(),
        Err(e) => return internal_error_response("Failed to list webhook deliveries", &e),
    };
    // Delivery history includes payloads/responses — gate reads like get_api_key.
    if let Err(resp) = authorize_key_for_session(
        key_ctx.as_ref(), &key,
        crate::auth::permissions::Permission::KeyReadAny,
        crate::auth::permissions::Permission::KeyReadOwn,
        "key:read:own",
    ) {
        return resp;
    }
    let key_id_str = id.to_string();
    let page = crate::api::pagination::clamp_page(params.page);
    let per_page = crate::api::pagination::clamp_per_page(params.per_page);
    match state.db.list_webhook_deliveries(&key_id_str, page, per_page).await {
        Ok((deliveries, total)) => {
            let deliveries = deliveries_for_reader(&state, key_ctx.as_ref(), deliveries).await;
            let total_pages = crate::api::pagination::total_pages(total as u64, per_page);
            let response = PaginatedResponse {
                data: deliveries,
                total: total as u64,
                page,
                per_page,
                total_pages,
            };
            (StatusCode::OK, Json(serde_json::to_value(response).unwrap())).into_response()
        }
        Err(e) => {
            internal_error_response("Failed to list webhook deliveries", &e)
        }
    }
}
