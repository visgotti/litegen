use super::*;

fn logs_to_csv(logs: &[RequestLog]) -> String {
    let mut wtr = csv::Writer::from_writer(vec![]);
    let _ = wtr.write_record(["id","model","provider","status","media_type","cost_usd","latency_ms","created_at","error"]);
    for l in logs {
        let _ = wtr.write_record([
            &l.id,
            &l.model,
            &l.provider,
            &format!("{}", l.status),
            &format!("{:?}", l.media_type).to_lowercase(),
            &l.cost_usd.to_string(),
            &l.latency_ms.to_string(),
            &l.created_at.to_rfc3339(),
            l.error.as_deref().unwrap_or(""),
        ]);
    }
    String::from_utf8(wtr.into_inner().unwrap_or_default()).unwrap_or_default()
}

fn audit_to_csv(entries: &[AuditLogEntry]) -> String {
    let mut wtr = csv::Writer::from_writer(vec![]);
    let _ = wtr.write_record(["id","actor_key_id","actor_label","action","target_type","target_id","before_json","after_json","created_at"]);
    for e in entries {
        let _ = wtr.write_record([
            &e.id,
            e.actor_key_id.as_deref().unwrap_or(""),
            &e.actor_label,
            &e.action,
            &e.target_type,
            &e.target_id,
            e.before_json.as_deref().unwrap_or(""),
            e.after_json.as_deref().unwrap_or(""),
            &e.created_at.to_rfc3339(),
        ]);
    }
    String::from_utf8(wtr.into_inner().unwrap_or_default()).unwrap_or_default()
}

fn csv_response(body: String, filename: &str) -> axum::response::Response {
    use axum::http::header;
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8".to_string()),
            (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{}\"", filename)),
        ],
        body,
    ).into_response()
}

/// GET /v1/stats — Get aggregate usage statistics.
///
/// `metadata.<key>=<value>` (repeatable) narrows them to the requests whose
/// `metadata` holds every pair: spend per project, per asset (L17).
#[utoipa::path(
    get,
    path = "/v1/stats",
    responses(
        (status = 200, description = "Usage statistics", body = ProxyStats),
        (status = 400, description = "A `metadata.<key>` filter names a key metadata cannot hold", body = ErrorResponse),
    ),
    tag = "Dashboard"
)]
pub async fn get_stats(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
    Query(pairs): Query<Vec<(String, String)>>,
) -> impl IntoResponse {
    // Tenant scope: require an active org; stats are computed over org (+ app when set).
    let org_id = match key_ctx.as_ref().and_then(|c| c.org_id.as_deref()) {
        Some(o) => o,
        None => return forbidden_no_org(),
    };
    let app_id = key_ctx.as_ref().and_then(|c| c.app_id.as_deref());
    let metadata = match metadata_filter(&pairs) {
        Ok(m) => m,
        Err(resp) => return resp,
    };
    match state.db.get_stats_for_tenant(org_id, app_id, &metadata).await {
        Ok(stats) => (StatusCode::OK, Json(serde_json::to_value(stats).unwrap())).into_response(),
        Err(e) => {
            internal_error_response("Failed to get stats", &e)
        }
    }
}

#[derive(Deserialize)]
pub struct LogsQuery {
    pub page: Option<u32>,
    pub per_page: Option<u32>,
    pub model: Option<String>,
    pub provider: Option<String>,
    pub status: Option<String>,
    pub from: Option<String>,
    pub to: Option<String>,
    pub format: Option<String>,
}

/// GET /v1/logs — Paginated + filtered request logs. Supports `?format=csv`.
///
/// `metadata.<key>=<value>` (repeatable) keeps the requests whose `metadata`
/// holds every pair (L17).
#[utoipa::path(
    get,
    path = "/v1/logs",
    params(
        ("page" = Option<u32>, Query, description = "Page number"),
        ("per_page" = Option<u32>, Query, description = "Items per page"),
    ),
    responses(
        (status = 200, description = "Request logs", body = PaginatedResponse<RequestLog>),
        (status = 400, description = "A `metadata.<key>` filter names a key metadata cannot hold", body = ErrorResponse),
    ),
    tag = "Dashboard"
)]
pub async fn get_logs_filtered(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
    Query(query): Query<LogsQuery>,
    Query(pairs): Query<Vec<(String, String)>>,
) -> impl IntoResponse {
    use crate::auth::permissions::Permission;
    // Session users with only KeyReadOwn (no KeyReadAny) see an empty result for now,
    // since log rows are not user-scoped. For simplicity, session-users without
    // KeyReadAny get an empty list (logs are tied to provider, not user-owned keys yet).
    if let Some(ref ctx) = key_ctx {
        if ctx.user.is_some() && !ctx.permissions.contains(&Permission::KeyReadAny) {
            if !ctx.permissions.contains(&Permission::KeyReadOwn) {
                return (StatusCode::FORBIDDEN, Json(error_response("key:read:own permission required", 403))).into_response();
            }
            // KeyReadOwn only — return empty (logs are not filtered by key owner yet)
            let response = crate::types::PaginatedResponse {
                data: Vec::<crate::types::RequestLog>::new(),
                total: 0u64,
                page: query.page.unwrap_or(1),
                per_page: query.per_page.unwrap_or(50),
                total_pages: 0u32,
            };
            return (StatusCode::OK, Json(serde_json::to_value(response).unwrap())).into_response();
        }
    }
    // Tenant scope: require an active org; logs are restricted to org (+ app when set).
    let org_id = match key_ctx.as_ref().and_then(|c| c.org_id.as_deref()) {
        Some(o) => o,
        None => return forbidden_no_org(),
    };
    let app_id = key_ctx.as_ref().and_then(|c| c.app_id.as_deref());

    let is_csv = query.format.as_deref() == Some("csv");
    let page = crate::api::pagination::clamp_page(query.page.unwrap_or(1));
    let per_page = if is_csv {
        10000
    } else {
        crate::api::pagination::clamp_per_page(query.per_page.unwrap_or(crate::api::pagination::DEFAULT_PER_PAGE))
    };

    // Push the optional model/provider/status/date filters + pagination + count
    // down to the DB so a filtered or deep-page query returns the true matching
    // set and total — not a slice of a truncated in-memory window. Unparseable
    // date bounds are ignored (as the old lexicographic compare effectively did).
    let metadata = match metadata_filter(&pairs) {
        Ok(m) => m,
        Err(resp) => return resp,
    };
    let filter = crate::db::RequestLogFilter {
        model: query.model.as_deref(),
        provider: query.provider.as_deref(),
        status: query.status.as_deref(),
        from: query.from.as_deref().and_then(parse_rfc3339_utc),
        to: query.to.as_deref().and_then(parse_rfc3339_utc),
        metadata: &metadata,
    };
    let (rows, total) = match state.db
        .get_request_logs_for_tenant_filtered(org_id, app_id, &filter, page, per_page)
        .await
    {
        Ok(pair) => pair,
        Err(e) => {
            return internal_error_response("Failed to get tenant logs", &e);
        }
    };

    if is_csv {
        // CSV export takes the (DB-filtered) first `per_page` (10k) rows.
        let date = chrono::Utc::now().format("%Y%m%d").to_string();
        let filename = format!("logs-{}.csv", date);
        return csv_response(logs_to_csv(&rows), &filename);
    }

    let total_pages = crate::api::pagination::total_pages(total, per_page);
    let response = PaginatedResponse {
        data: rows,
        total,
        page,
        per_page,
        total_pages,
    };
    (StatusCode::OK, Json(serde_json::to_value(response).unwrap())).into_response()
}

/// The `metadata.<key>=<value>` pairs of a `/v1/logs` or `/v1/stats` query
/// (L17), or the 400 for a key no request's `metadata` can hold.
fn metadata_filter(pairs: &[(String, String)]) -> Result<Vec<(String, String)>, axum::response::Response> {
    pairs
        .iter()
        .filter_map(|(k, v)| Some((k.strip_prefix("metadata.")?, v)))
        .map(|(k, v)| {
            if crate::api::middleware::validator::is_metadata_key(k) {
                Ok((k.to_string(), v.clone()))
            } else {
                Err((StatusCode::BAD_REQUEST, Json(error_response(
                    &format!("metadata.{k}: a metadata key is 1-64 letters, digits, '_', '.' or '-'"), 400,
                ))).into_response())
            }
        })
        .collect()
}

/// Parse an RFC-3339 timestamp into UTC, returning `None` on failure so an
/// unparseable filter bound is simply ignored rather than 400ing the request.
fn parse_rfc3339_utc(s: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    chrono::DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|dt| dt.with_timezone(&chrono::Utc))
}

#[derive(Deserialize)]
pub struct AuditQuery {
    pub actor_key_id: Option<String>,
    pub action: Option<String>,
    pub from: Option<String>,
    pub to: Option<String>,
    pub page: Option<u32>,
    pub per_page: Option<u32>,
    pub format: Option<String>,
    /// The master key only: the org whose entries to read (`api::audit::readable_audit_org`).
    pub org_id: Option<String>,
}

/// GET /v1/audit — List audit log entries (admin scope required). Supports `?format=csv`.
/// Live: `curl https://app.litegen.ai/api/v1/audit -H "Authorization: Bearer sk_live_..."`
#[utoipa::path(
    get,
    path = "/v1/audit",
    params(
        ("actor_key_id" = Option<String>, Query, description = "Filter by actor API key ID"),
        ("action" = Option<String>, Query, description = "Filter by action, e.g. key.create"),
        ("from" = Option<String>, Query, description = "ISO 8601 lower bound (inclusive)"),
        ("to" = Option<String>, Query, description = "ISO 8601 upper bound (inclusive)"),
        ("page" = Option<u32>, Query, description = "Page number (default 1)"),
        ("per_page" = Option<u32>, Query, description = "Items per page (default 50)"),
        ("format" = Option<String>, Query, description = "Set to `csv` for a CSV export"),
        ("org_id" = Option<String>, Query, description = "The master key only: the organization whose entries to read. Omit for the org the caller acts in (the hosted master key: the entries filed under no org). Anyone else may name only their own."),
    ),
    responses(
        (status = 200, description = "Paginated audit log entries (or a CSV attachment when format=csv)", body = PaginatedResponse<crate::types::AuditLogEntry>),
        (status = 403, description = "Forbidden (audit:read required, or `org_id` names another organization)", body = ErrorResponse),
    ),
    tag = "Admin"
)]
pub async fn list_audit(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
    Query(query): Query<AuditQuery>,
) -> impl IntoResponse {
    use crate::auth::permissions::Permission;
    // Session users need AuditRead; Bearer/master key passes through (existing admin scope check)
    if let Some(ref ctx) = key_ctx {
        if ctx.user.is_some() && !ctx.permissions.contains(&Permission::AuditRead) {
            return (StatusCode::FORBIDDEN, Json(error_response("audit:read permission required", 403))).into_response();
        }
    }
    // Tenant scope: the entries filed under the org the caller acts in, or
    // the one the master key names (`api::audit::readable_audit_org`).
    let org = match key_ctx.as_ref().map(|c| crate::api::audit::readable_audit_org(state.mode, c, query.org_id.as_deref())) {
        Some(Ok(org)) => org,
        Some(Err(crate::api::audit::AuditRefusal::OtherOrg)) => {
            return (StatusCode::FORBIDDEN, Json(error_response("org_id may only name your own organization", 403))).into_response();
        }
        Some(Err(crate::api::audit::AuditRefusal::NoOrg)) | None => return forbidden_no_org(),
    };
    let is_csv = query.format.as_deref() == Some("csv");
    let page = crate::api::pagination::clamp_page(query.page.unwrap_or(1));
    let per_page = if is_csv {
        10000
    } else {
        crate::api::pagination::clamp_per_page(query.per_page.unwrap_or(crate::api::pagination::DEFAULT_PER_PAGE))
    };

    // Push the optional actor/action/date filters + pagination + count down to
    // the DB (true matching set + total, not a slice of a truncated window).
    let filter = crate::db::TenantAuditFilter {
        actor_key_id: query.actor_key_id.as_deref(),
        action: query.action.as_deref(),
        from: query.from.as_deref().and_then(parse_rfc3339_utc),
        to: query.to.as_deref().and_then(parse_rfc3339_utc),
    };
    let (rows, total) = match state.db
        .list_audit_log_for_tenant_filtered(org, &filter, page, per_page)
        .await
    {
        Ok(pair) => pair,
        Err(e) => {
            return internal_error_response("Failed to list audit log", &e);
        }
    };

    if is_csv {
        let date = chrono::Utc::now().format("%Y%m%d").to_string();
        let filename = format!("audit-{}.csv", date);
        return csv_response(audit_to_csv(&rows), &filename);
    }
    let total_pages = crate::api::pagination::total_pages(total, per_page);
    let response = PaginatedResponse {
        data: rows,
        total,
        page,
        per_page,
        total_pages,
    };
    (StatusCode::OK, Json(serde_json::to_value(response).unwrap())).into_response()
}

/// GET /v1/logs/{id}/artifact — Retrieve the stored artifact for a request log.
/// Live: `curl https://app.litegen.ai/api/v1/logs/{id}/artifact -H "Authorization: Bearer sk_live_..."`
#[utoipa::path(
    get,
    path = "/v1/logs/{id}/artifact",
    params(("id" = String, Path, description = "Request log / generation ID")),
    responses(
        (status = 200, description = "Stored request/response artifact", body = crate::types::RequestArtifact),
        (status = 404, description = "Artifact not found", body = ErrorResponse),
    ),
    tag = "Dashboard"
)]
pub async fn get_log_artifact(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
    Path(id): Path<String>,
) -> impl IntoResponse {
    // Tenant scope: require an active org.
    let ctx_org = match key_ctx.as_ref().and_then(|c| c.org_id.as_deref()) {
        Some(o) => o,
        None => return forbidden_no_org(),
    };
    match state.db.get_request_artifact(&id).await {
        Ok(Some(artifact)) => {
            // Cross-tenant isolation, fail-closed: the artifact must explicitly
            // belong to the caller's org. A missing org_id is NOT treated as
            // "visible to everyone" (which would leak any un-scoped artifact);
            // return 404 (same as not-found — don't reveal existence).
            if artifact.org_id.as_deref() != Some(ctx_org) {
                return (StatusCode::NOT_FOUND, Json(error_response("Artifact not found", 404))).into_response();
            }
            let mut artifact = artifact;
            // The read rule of `GET /v1/generations/{id}`: a session holding
            // only `generation:read:own` reads the artifacts of its own keys'
            // generations. A request that made no row (one that failed) is
            // attributed to no generation, so it takes `generation:read:any`.
            let row = state.db.get_generation(&artifact.request_id).await.ok().flatten();
            match row.as_ref() {
                Some(gen) => {
                    if let Err(resp) = authorize_generation_for_session(
                        &state, key_ctx.as_ref(), gen,
                        crate::auth::permissions::Permission::GenerationReadAny,
                        crate::auth::permissions::Permission::GenerationReadOwn,
                        "generation:read:own",
                    ).await {
                        return resp;
                    }
                }
                None => {
                    let read_own_session = key_ctx.as_ref().is_some_and(|c| {
                        c.user.is_some() && !c.permissions.contains(&crate::auth::permissions::Permission::GenerationReadAny)
                    });
                    if read_own_session {
                        return forbidden_perm_resp("generation:read:any");
                    }
                }
            }
            // An output kept by URL goes out as the app's access mode says,
            // like the generation it belongs to (`docs/storage-access.md`).
            if let (true, Some(stored)) = (artifact.output_kind == "url", artifact.output_value.clone()) {
                let (owner, index) = match row.as_ref() {
                    Some(gen) => (FileOwner::of(gen), generation_assets(gen).iter().position(|a| a.url == stored)),
                    None => (
                        FileOwner {
                            generation_id: artifact.request_id.clone(),
                            key_id: None,
                            app_id: artifact.app_id.clone(),
                            org_id: artifact.org_id.clone(),
                        },
                        None,
                    ),
                };
                let presenter = presenter_for(&state, key_ctx.as_ref(), &owner).await;
                artifact.output_value = Some(presenter.url(index, &stored).await.0);
            }
            // An image the log keeps inline (base64) goes out as the file route
            // hands that file out. Where the app keeps files to their owners
            // (`signed`, `private`), a caller outside the owner scope gets the
            // route, which refuses it, never the bytes.
            // With no row (its write failed), the key that made it is unknown, so
            // only a caller that passes the scope without one gets the bytes.
            if artifact.output_kind == "b64" && artifact.output_value.is_some() {
                let owner = match row.as_ref() {
                    Some(gen) => FileOwner::of(gen),
                    None => FileOwner {
                        generation_id: artifact.request_id.clone(),
                        key_id: None,
                        app_id: artifact.app_id.clone(),
                        org_id: artifact.org_id.clone(),
                    },
                };
                let policy = crate::access::policy_for(&state, owner.app_id.as_deref()).await;
                if policy.mode != crate::access::AccessMode::Public
                    && !crate::access::present::in_owner_scope(policy.owner_scope, key_ctx.as_ref(), &owner)
                {
                    // Withheld: always `url`, the file route (which refuses
                    // this caller) or none when nothing was kept, and no
                    // bytes, so nothing is truncated either.
                    let kept = row.as_ref().map(generation_assets).unwrap_or_default();
                    artifact.output_kind = "url".to_string();
                    artifact.output_truncated = false;
                    artifact.output_value = match kept.iter().position(|a| a.index == 0) {
                        Some(i) => {
                            let presenter = presenter_for(&state, key_ctx.as_ref(), &owner).await;
                            Some(presenter.url(Some(i), &kept[i].url).await.0)
                        }
                        None => None,
                    };
                }
            }
            (StatusCode::OK, Json(serde_json::to_value(artifact).unwrap())).into_response()
        }
        Ok(None) => (StatusCode::NOT_FOUND, Json(error_response("Artifact not found", 404))).into_response(),
        Err(e) => {
            internal_error_response("Failed to get request artifact", &e)
        }
    }
}

/// Fire-and-forget audit log insert.  The write is spawned so it doesn't
/// block the response.  Any DB error is only logged, never surfaced.
/// Every caller acts in an org (each answers 403 to one that acts in none
/// first), and the entry is filed under it; see `api::audit::audit_org`.
pub(super) fn log_audit(
    db: Arc<dyn crate::db::DatabaseStore>,
    key_ctx: Option<&KeyContext>,
    action: &str,
    target_type: &str,
    target_id: &str,
    before_json: Option<serde_json::Value>,
    after_json: Option<serde_json::Value>,
) {
    let actor_key_id = key_ctx.and_then(|c| c.key_id).map(|id| id.to_string());
    // A signed-in person (session or OAuth grant) by email, as the org and
    // user audit entries name them; a key by its id; else the master key.
    let actor_label = key_ctx
        .and_then(|c| c.user.as_ref().map(|u| u.email.clone()).or_else(|| c.key_id.map(|id| id.to_string())))
        .unwrap_or_else(|| "master-key".to_string());
    let action = action.to_string();
    let target_type = target_type.to_string();
    let target_id = target_id.to_string();
    let before = before_json.map(|v| v.to_string());
    let after = after_json.map(|v| v.to_string());
    let org_id = key_ctx.and_then(|c| c.org_id.clone());

    tokio::spawn(async move {
        let entry = crate::types::AuditLogEntry {
            id: format!("audit-{}", Uuid::new_v4()),
            actor_key_id,
            actor_label,
            action,
            target_type,
            target_id,
            before_json: before,
            after_json: after,
            created_at: chrono::Utc::now(),
            org_id,
        };
        if let Err(e) = db.insert_audit_log(&entry).await {
            tracing::warn!(error = %e, "Failed to insert audit log entry");
        }
    });
}
