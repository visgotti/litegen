use super::*;
use crate::api::date_range::{parse_range, TimeRange};
use crate::api::errors::{error, forbidden, missing_permission, somebody_elses};
use crate::api::export::Csv;
use crate::api::middleware::is_platform_admin;
use crate::api::names::Names;
use crate::api::narrow::{self, said};
use crate::api::pagination::{page_of, PageQuery};
use crate::auth::permissions::Permission;
use crate::db::listed::beginning;
use crate::db::AuditLogOrg;
use crate::management::sql::MOST_OF_AN_ERROR;

const LOGS_CSV: Csv<RequestLog> = Csv {
    name: "logs",
    // Scripts read them by their place, so a new one comes last.
    columns: &[
        "id",
        "model",
        "provider",
        "status",
        "media_type",
        "cost_usd",
        "latency_ms",
        "created_at",
        "error",
        "left_out",
        "key_id",
        "key_name",
        "user_id",
        "user_email",
        "end_user",
        "tags",
        "cache_hit",
    ],
    record: |l| {
        vec![
            l.id.clone(),
            l.model.clone(),
            l.provider.clone(),
            l.status.to_string(),
            format!("{:?}", l.media_type).to_lowercase(),
            l.cost_usd.to_string(),
            l.latency_ms.to_string(),
            l.created_at.to_rfc3339(),
            l.error.clone().unwrap_or_default(),
            l.left_out.join(" "),
            l.key_id.clone().unwrap_or_default(),
            l.key_name.clone().unwrap_or_default(),
            l.user_id.clone().unwrap_or_default(),
            l.user_email.clone().unwrap_or_default(),
            l.end_user.clone().unwrap_or_default(),
            l.tags.join(","),
            l.cache_hit.to_string(),
        ]
    },
};

const AUDIT_CSV: Csv<AuditLogEntry> = Csv {
    name: "audit",
    columns: &[
        "id",
        "actor_key_id",
        "actor_label",
        "action",
        "target_type",
        "target_id",
        "before_json",
        "after_json",
        "created_at",
        "left_out",
        "actor_user_id",
    ],
    record: |e| {
        vec![
            e.id.clone(),
            e.actor_key_id.clone().unwrap_or_default(),
            e.actor_label.clone(),
            e.action.clone(),
            e.target_type.clone(),
            e.target_id.clone(),
            e.before_json.clone().unwrap_or_default(),
            e.after_json.clone().unwrap_or_default(),
            e.created_at.to_rfc3339(),
            e.left_out.join(" "),
            e.actor_user_id.clone().unwrap_or_default(),
        ]
    },
};

/// The filter [`metadata_filter`] reads, as the document publishes it.
#[derive(utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
#[allow(dead_code)] // Only the document reads it: a query can't be deserialized into a map.
struct MetadataQuery {
    /// Only the requests whose `metadata` holds every pair given:
    /// `metadata[project]=castle`. `metadata.project=castle` is the same.
    #[param(style = DeepObject, explode)]
    metadata: Option<std::collections::HashMap<String, String>>,
}

/// How many days `/v1/stats` covers when the caller doesn't say, and the most
/// it covers.
const STATS_DAYS: u32 = 30;
const MAX_STATS_DAYS: u32 = 365;

#[derive(Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct StatsQuery {
    /// How many days back to count, 1 to 365 (default 30)
    #[param(minimum = 1, maximum = 365, default = 30)]
    pub days: Option<u32>,
    /// The master key only: the organization whose requests to count
    pub org_id: Option<String>,
}

/// GET /v1/stats — Get aggregate usage statistics.
///
/// They cover the last 30 days, or the `days` asked for, up to 365; `since`
/// says from when. `requests_per_minute` is the last minute's, and
/// `latency_percentiles` the last hour's.
///
/// `metadata[<key>]=<value>` (repeatable) narrows them to the requests whose
/// `metadata` holds every pair: spend per project, per asset. For somebody who
/// may read only their own requests (a Member, a Viewer, a key that acts for
/// one) they are then of those alone.
#[utoipa::path(
    get,
    path = "/v1/stats",
    params(StatsQuery, MetadataQuery),
    responses(
        (status = 200, description = "Usage statistics", body = ProxyStats),
        (status = 400, description = "`invalid_days`: `days` is not from 1 to 365. Or a `metadata[<key>]` filter names a key metadata cannot hold", body = ErrorResponse),
        (status = 403, description = "`no_active_org`: the caller acts in no organization, and named none in `org_id`. `forbidden`: `org_id` names another organization than the caller's, or the master key narrows another organization's requests by `metadata`, which it isn't shown", body = ErrorResponse),
    ),
    tag = "Dashboard"
)]
pub async fn get_stats(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
    ApiQuery(query): ApiQuery<StatsQuery>,
    ApiQuery(pairs): ApiQuery<Vec<(String, String)>>,
) -> impl IntoResponse {
    let Reader { org_id, app_id, made_by, outside } = match reader(key_ctx.as_ref(), said(&query.org_id), Permission::KeyReadAny, Permission::KeyReadOwn) {
        Ok(reader) => reader,
        Err(resp) => return resp,
    };
    let metadata = match metadata_filter(&pairs, outside) {
        Ok(m) => m,
        Err(resp) => return resp,
    };
    // The figures are the whole organization's (the app's, for a caller that acts in one), whoever of its people asks. What
    // its requests carry isn't for everybody, so narrowed by that they are of those whose rows the caller reads.
    let made_by = made_by.filter(|_| !metadata.is_empty());
    let days = query.days.unwrap_or(STATS_DAYS);
    if !(1..=MAX_STATS_DAYS).contains(&days) {
        return management::bad_request("invalid_days", &format!("days must be from 1 to {MAX_STATS_DAYS}, not {days}"));
    }
    match state.db.get_stats_for_tenant(org_id, app_id, made_by, &metadata, days).await {
        Ok(stats) => Json(stats).into_response(),
        Err(e) => internal_error_response("Failed to get stats", &e),
    }
}

#[derive(Default, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct LogsQuery {
    /// One request, by its id: a generation's id is its request's
    pub id: Option<String>,
    /// Only this model's requests
    pub model: Option<String>,
    /// Only this provider's requests
    pub provider: Option<String>,
    /// Only requests of this status
    #[param(value_type = narrow::LoggedStatus, inline, required = false)]
    pub status: Option<String>,
    /// Only this medium
    #[param(value_type = MediaType, inline, required = false)]
    pub media_type: Option<String>,
    /// Only what was asked for with this API key, by the key's id
    pub key_id: Option<String>,
    /// Only what this person asked for, signed in or with a key that was theirs, by the account's id
    pub user_id: Option<String>,
    /// Only what was asked for this end user (`X-Litegen-End-User`)
    pub end_user: Option<String>,
    /// Only what carries this tag (`X-Litegen-Tags`)
    pub tag: Option<String>,
    /// From when: an RFC 3339 time, or a day (`YYYY-MM-DD`, in UTC) from its start
    pub from: Option<String>,
    /// Until when, included: an RFC 3339 time, or a day (`YYYY-MM-DD`, in UTC) to its end
    pub to: Option<String>,
    /// Set to `csv` for a CSV export of 10,000 rows a page
    pub format: Option<String>,
    /// The master key only: the organization whose requests to read
    pub org_id: Option<String>,
}

/// Whose rows a caller's list holds, and how much of each. The lists of requests and of generations, one row of the log
/// and the figures over it all ask [`reader`].
pub(super) struct Reader<'a> {
    pub(super) org_id: &'a str,
    /// For a caller that acts in an app, only that app's.
    pub(super) app_id: Option<&'a str>,
    /// For a person who may read only their own, and a key that acts for one, those they made.
    pub(super) made_by: Option<&'a str>,
    /// Whether it is whoever runs the gateway, in an organization that isn't theirs. They read whose a request was, for
    /// what model, what it cost and why it failed: never what was asked for, or what came of it.
    pub(super) outside: bool,
}

/// Who reads the rows of `org_id`, or of the organization they act in: the master key any organization's, everybody else
/// their own. `any` and `own` are what a person needs to read everybody's rows, and their own.
pub(super) fn reader<'a>(
    key_ctx: Option<&'a KeyContext>,
    org_id: Option<&'a str>,
    any: Permission,
    own: Permission,
) -> Result<Reader<'a>, axum::response::Response> {
    let made_by = listed_makers(key_ctx, any, own)?;
    let operator = key_ctx.is_some_and(is_platform_admin);
    match (org_id, key_ctx.and_then(|c| c.org_id.as_deref())) {
        (named, Some(acts_in)) if named.is_none_or(|named| named == acts_in) => {
            Ok(Reader { org_id: acts_in, app_id: key_ctx.and_then(|c| c.app_id.as_deref()), made_by, outside: false })
        }
        (Some(org_id), _) if operator => Ok(Reader { org_id, app_id: None, made_by: None, outside: true }),
        (Some(_), _) => Err(forbidden("org_id may only name your own organization")),
        (None, _) if operator => Err(error(StatusCode::FORBIDDEN, "no_active_org", "The master key acts in no organization of its own: name one with org_id")),
        (None, _) => Err(no_active_org_response()),
    }
}

/// One reading of the log: whose requests, who reads them, and what narrows them.
struct Asked {
    key_ctx: Option<KeyContext>,
    org_id: String,
    app_id: Option<String>,
    made_by: Option<String>,
    outside: bool,
    query: LogsQuery,
    provider: Option<String>,
    status: Option<String>,
    media_type: Option<MediaType>,
    key_id: Option<String>,
    user_id: Option<String>,
    metadata: Vec<(String, String)>,
    range: TimeRange,
}

impl Asked {
    /// All that the caller reads, before anything of `query` but its `org_id` narrows it.
    fn all(key_ctx: Option<KeyContext>, query: LogsQuery) -> Result<Self, axum::response::Response> {
        let Reader { org_id, app_id, made_by, outside } = reader(key_ctx.as_ref(), said(&query.org_id), Permission::KeyReadAny, Permission::KeyReadOwn)?;
        let (org_id, app_id, made_by) = (org_id.to_string(), app_id.map(str::to_string), made_by.map(str::to_string));
        let (provider, status, media_type, key_id, user_id) = (None, None, None, None, None);
        Ok(Self { key_ctx, org_id, app_id, made_by, outside, query, provider, status, media_type, key_id, user_id, metadata: Vec::new(), range: (None, None) })
    }

    /// What `query` and `pairs` leave of it, or the refusal of a filter that nothing can match.
    async fn narrowed(state: &AppState, key_ctx: Option<KeyContext>, query: LogsQuery, pairs: &[(String, String)]) -> Result<Self, axum::response::Response> {
        let mut asked = Self::all(key_ctx, query)?;
        let query = &asked.query;
        let provider = said(&query.provider).map(str::to_ascii_lowercase);
        let status = narrow::status(said(&query.status), &narrow::LOGGED)?;
        let media_type = narrow::media_type(said(&query.media_type))?;
        let (key_id, user_id) = (narrow::key_id(said(&query.key_id))?, narrow::user_id(said(&query.user_id))?);
        let (metadata, range) = (metadata_filter(pairs, asked.outside)?, parse_range(query.from.as_deref(), query.to.as_deref())?);
        narrow::asked_for(state, Some(&asked.org_id), provider.as_deref(), said(&query.model)).await?;
        (asked.provider, asked.status, asked.media_type, asked.key_id, asked.user_id) = (provider, status, media_type, key_id, user_id);
        (asked.metadata, asked.range) = (metadata, range);
        Ok(asked)
    }

    fn filter(&self) -> crate::db::RequestLogFilter<'_> {
        crate::db::RequestLogFilter {
            id: said(&self.query.id),
            made_by: self.made_by.as_deref(),
            model: said(&self.query.model),
            provider: self.provider.as_deref(),
            status: self.status.as_deref(),
            media_type: self.media_type.map(MediaType::as_str),
            key_id: self.key_id.as_deref(),
            user_id: self.user_id.as_deref(),
            end_user: said(&self.query.end_user),
            tag: said(&self.query.tag),
            from: self.range.0,
            to: self.range.1,
            metadata: &self.metadata,
        }
    }

    /// `rows` as this reader is shown them: by name whose each was, and nothing that isn't theirs to read.
    async fn shown(&self, db: &dyn crate::db::DatabaseStore, mut rows: Vec<RequestLog>) -> Result<Vec<RequestLog>, sqlx::Error> {
        for row in rows.iter_mut().filter(|_| self.outside) {
            row.metadata = None;
            row.error = row.error.take().map(|error| beginning(error, MOST_OF_AN_ERROR));
        }
        Names::told(db, self.key_ctx.as_ref(), Some(&self.org_id)).of_requests(&mut rows).await?;
        Ok(rows)
    }
}

/// GET /v1/logs — Paginated + filtered request logs. Supports `?format=csv`.
///
/// Each says whose it was: the key, the person, the end user and the tags,
/// and any of them narrows the list. A person who may read only their own (a
/// Member or a Viewer) finds the requests they made, signed in or with an API
/// key they own, and so does such a key.
///
/// `metadata[<key>]=<value>` (repeatable) keeps the requests whose `metadata`
/// holds every pair. An `error` over 16 KiB isn't in a list: its row says so
/// in `left_out`, and `GET /v1/logs/{id}` has it.
#[utoipa::path(
    get,
    path = "/v1/logs",
    params(PageQuery, LogsQuery, MetadataQuery),
    responses(
        (status = 200, description = "Request logs (or a CSV attachment when format=csv; `X-Litegen-Truncated: 10000 of 12345` says that later rows match too, and `page` gets them; its column `left_out` names what a row leaves out because it is large). The master key reads another organization's rows without their `metadata`, and at most 2 KB of an `error`", body = PaginatedResponse<RequestLog>),
        (status = 400, description = "`invalid_status`, `invalid_media_type`: no request can have that one; the message lists them. `unknown_provider`, `unknown_model`: litegen has none by that name, and no request was for it. `invalid_key_id`, `invalid_user_id`: it is a public id or an e-mail address, and not the id. `invalid_date`: `from` or `to` is neither a day nor an RFC 3339 time, or `from` is after `to`. Or a `metadata[<key>]` filter names a key metadata cannot hold", body = ErrorResponse),
        (status = 403, description = "`no_active_org`: the caller acts in no organization, and named none in `org_id`. `forbidden`: `org_id` names another organization than the caller's, or the master key narrows another organization's requests by `metadata`, which it isn't shown", body = ErrorResponse),
    ),
    tag = "Dashboard"
)]
pub async fn get_logs_filtered(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
    ApiQuery(page): ApiQuery<PageQuery>,
    ApiQuery(query): ApiQuery<LogsQuery>,
    ApiQuery(pairs): ApiQuery<Vec<(String, String)>>,
) -> axum::response::Response {
    let asked = match Asked::narrowed(&state, key_ctx, query, &pairs).await {
        Ok(asked) => asked,
        Err(resp) => return resp,
    };
    let (page, per_page) = page.page();
    if asked.query.format.as_deref() == Some("csv") {
        let asked = Arc::new(asked);
        return LOGS_CSV
            .answer(page, move |batch, most| {
                let (state, asked) = (state.clone(), asked.clone());
                async move {
                    let mut found = state.db.export_request_logs(&asked.org_id, asked.app_id.as_deref(), &asked.filter(), &batch, most).await?;
                    found.rows = asked.shown(&*state.db, found.rows).await?;
                    Ok(found)
                }
            })
            .await;
    }
    let found = async {
        let (rows, total) = state.db.get_request_logs_for_tenant_filtered(&asked.org_id, asked.app_id.as_deref(), &asked.filter(), page, per_page).await?;
        Ok::<_, sqlx::Error>((asked.shown(&*state.db, rows).await?, total))
    };
    match found.await {
        Ok((rows, total)) => page_of(rows, total, page, per_page),
        Err(e) => internal_error_response("Failed to get tenant logs", &e),
    }
}

#[derive(Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct LogEntryQuery {
    /// The master key only: the organization whose request it is (`GET /v1/spend/logs` says that)
    pub org_id: Option<String>,
}

/// GET /v1/logs/{id} — One request's log row, for whoever finds it in `GET /v1/logs`.
#[utoipa::path(
    get,
    path = "/v1/logs/{id}",
    params(("id" = String, Path, description = "Request log ID, which is the generation's when the request made one"), LogEntryQuery),
    responses(
        (status = 200, description = "The row, as `GET /v1/logs` lists it, but with all of its `error` and `metadata`, however large (to the master key, in another organization, as the list has it)", body = RequestLog),
        (status = 403, description = "`no_active_org`: the caller acts in no organization, and named none in `org_id`. `forbidden`: `org_id` names another organization than the caller's", body = ErrorResponse),
        (status = 404, description = "No such request, or not one of the caller's list", body = ErrorResponse),
    ),
    tag = "Dashboard"
)]
pub async fn get_log(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
    ApiPath(id): ApiPath<String>,
    ApiQuery(LogEntryQuery { org_id }): ApiQuery<LogEntryQuery>,
) -> axum::response::Response {
    let asked = match Asked::all(key_ctx, LogsQuery { id: Some(id), org_id, ..Default::default() }) {
        Ok(asked) => asked,
        Err(resp) => return resp,
    };
    let found = async {
        let (rows, _) = state.db.get_request_logs_for_tenant_filtered(&asked.org_id, asked.app_id.as_deref(), &asked.filter(), 1, 1).await?;
        asked.shown(&*state.db, rows).await
    };
    match found.await {
        Ok(mut rows) => match rows.pop() {
            Some(row) => Json(row).into_response(),
            None => error(StatusCode::NOT_FOUND, "log_not_found", "Request log not found"),
        },
        Err(e) => internal_error_response("Failed to get a request log", &e),
    }
}

/// The `metadata[<key>]=<value>` pairs of a `/v1/logs` or `/v1/stats` query
/// (L17), also written `metadata.<key>=<value>`, or the 400 for a key no
/// request's `metadata` can hold. A reader from [`outside`](Reader::outside),
/// who isn't shown it, may not ask by it either (403): how many requests carry
/// a value would tell them.
fn metadata_filter(pairs: &[(String, String)], outside: bool) -> Result<Vec<(String, String)>, axum::response::Response> {
    let asked: Vec<(String, String)> = pairs
        .iter()
        .filter_map(|(k, v)| Some((crate::api::extract::key_in("metadata", k)?, v)))
        .map(|(k, v)| {
            if crate::api::middleware::validator::is_metadata_key(k) {
                Ok((k.to_string(), v.clone()))
            } else {
                Err(error(StatusCode::BAD_REQUEST, "invalid_metadata_key", &format!("metadata.{k}: a metadata key is 1-64 letters, digits, '_', '.' or '-'")))
            }
        })
        .collect::<Result<_, _>>()?;
    if outside && !asked.is_empty() {
        return Err(forbidden(
            "a request's metadata is its organization's own: you read another organization's requests without it, and can't narrow them by it",
        ));
    }
    Ok(asked)
}

#[derive(Clone, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct AuditQuery {
    /// Only what this one did: a person by their id, or by the e-mail address they had then; an API key by its id;
    /// `master-key`; or `system` for litegen itself
    pub actor: Option<String>,
    /// Only what this API key did, by its id
    pub actor_key_id: Option<String>,
    /// Filter by action, e.g. key.create
    pub action: Option<String>,
    /// Only what was done to this one, by its id: a key, an account, an application…
    pub target_id: Option<String>,
    /// From when: an RFC 3339 time, or a day (`YYYY-MM-DD`, in UTC) from its start
    pub from: Option<String>,
    /// Until when, included: an RFC 3339 time, or a day (`YYYY-MM-DD`, in UTC) to its end
    pub to: Option<String>,
    /// Set to `csv` for a CSV export of 10,000 rows a page
    pub format: Option<String>,
    /// The master key only: the organization whose entries to read. Omit for the org the caller acts in (the hosted
    /// master key: the entries filed under no org). Anyone else may name only their own.
    pub org_id: Option<String>,
}

impl AuditQuery {
    /// The entries it asks for: `from` and `to` as they were read.
    fn filter(&self, (from, to): TimeRange) -> crate::db::TenantAuditFilter<'_> {
        crate::db::TenantAuditFilter {
            id: None,
            actor_key_id: said(&self.actor_key_id),
            actor: said(&self.actor),
            action: said(&self.action),
            target_id: said(&self.target_id),
            from,
            to,
        }
    }
}

/// GET /v1/audit — List audit log entries (admin scope required). Supports `?format=csv`.
/// What a removal took is named in `before_json`: a person by their e-mail address,
/// a key or an application by its name.
/// What a change found or left (`before_json`, `after_json`) isn't in a list
/// when it is over 16 KiB: its entry says so in `left_out`, and `GET
/// /v1/audit/{id}` has it.
/// Live: `curl http://localhost:4000/v1/audit -H "Authorization: Bearer sk_live_..."`
#[utoipa::path(
    get,
    path = "/v1/audit",
    params(PageQuery, AuditQuery),
    responses(
        (status = 200, description = "Paginated audit log entries (or a CSV attachment when format=csv; `X-Litegen-Truncated: 10000 of 12345` says that later entries match too, and `page` gets them; its column `left_out` names what an entry leaves out because it is large)", body = PaginatedResponse<crate::types::AuditLogEntry>),
        (status = 400, description = "`invalid_date`: `from` or `to` is neither a day nor an RFC 3339 time, or `from` is after `to`", body = ErrorResponse),
        (status = 403, description = "`forbidden_permission`: a role that doesn't read the audit log. `forbidden`: `org_id` names another organization", body = ErrorResponse),
    ),
    tag = "Admin"
)]
pub async fn list_audit(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
    ApiQuery(page): ApiQuery<PageQuery>,
    ApiQuery(query): ApiQuery<AuditQuery>,
) -> impl IntoResponse {
    let org = match audit_reader(state.mode, key_ctx.as_ref(), query.org_id.as_deref()) {
        Ok(org) => org,
        Err(resp) => return resp,
    };
    let (from, to) = match parse_range(query.from.as_deref(), query.to.as_deref()) {
        Ok(range) => range,
        Err(resp) => return resp,
    };
    let (page, per_page) = page.page();
    if query.format.as_deref() == Some("csv") {
        let of = match org {
            AuditLogOrg::Org(org) => Some(org.to_string()),
            AuditLogOrg::NoOrg => None,
        };
        let asked = Arc::new((of, query.clone()));
        return AUDIT_CSV
            .answer(page, move |batch, most| {
                let (state, asked) = (state.clone(), asked.clone());
                async move {
                    let (of, query) = &*asked;
                    let org = of.as_deref().map_or(AuditLogOrg::NoOrg, AuditLogOrg::Org);
                    state.db.export_audit_log(org, &query.filter((from, to)), &batch, most).await
                }
            })
            .await;
    }
    match state.db.list_audit_log_for_tenant_filtered(org, &query.filter((from, to)), page, per_page).await {
        Ok((rows, total)) => page_of(rows, total, page, per_page),
        Err(e) => internal_error_response("Failed to list audit log", &e),
    }
}

/// Whose entries the caller reads: those filed under the org they act in, or
/// under the one the master key names (`api::audit::readable_audit_org`). The
/// list and one entry of it ask the same.
fn audit_reader<'a>(mode: crate::config::Mode, key_ctx: Option<&'a KeyContext>, org_id: Option<&'a str>) -> Result<AuditLogOrg<'a>, axum::response::Response> {
    use crate::api::audit::{readable_audit_org, AuditRefusal};
    let ctx = key_ctx.ok_or_else(no_active_org_response)?;
    // Session users need AuditRead; Bearer/master key passes through (existing admin scope check)
    if ctx.user.is_some() && !ctx.permissions.contains(&Permission::AuditRead) {
        return Err(missing_permission("audit:read"));
    }
    readable_audit_org(mode, ctx, org_id).map_err(|refused| match refused {
        AuditRefusal::OtherOrg => forbidden("org_id may only name your own organization"),
        AuditRefusal::NoOrg => no_active_org_response(),
    })
}

#[derive(Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct AuditEntryQuery {
    /// The master key only: the organization the entry is filed under. Omit for the org the caller acts in (the hosted
    /// master key: an entry filed under no org).
    pub org_id: Option<String>,
}

/// GET /v1/audit/{id} — One audit log entry, all of it, for whoever finds it in `GET /v1/audit`.
#[utoipa::path(
    get,
    path = "/v1/audit/{id}",
    params(("id" = String, Path, description = "Audit log entry ID"), AuditEntryQuery),
    responses(
        (status = 200, description = "The entry, with what the change found and what it left, however large", body = crate::types::AuditLogEntry),
        (status = 403, description = "`forbidden_permission`: a role that doesn't read the audit log. `forbidden`: `org_id` names another organization", body = ErrorResponse),
        (status = 404, description = "`audit_entry_not_found`: no such entry in the caller's log", body = ErrorResponse),
    ),
    tag = "Admin"
)]
pub async fn get_audit_entry(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
    ApiPath(id): ApiPath<String>,
    ApiQuery(query): ApiQuery<AuditEntryQuery>,
) -> axum::response::Response {
    let org = match audit_reader(state.mode, key_ctx.as_ref(), query.org_id.as_deref()) {
        Ok(org) => org,
        Err(resp) => return resp,
    };
    let filter = crate::db::TenantAuditFilter { id: Some(&id), ..Default::default() };
    match state.db.list_audit_log_for_tenant_filtered(org, &filter, 1, 1).await {
        Ok((mut entries, _)) => match entries.pop() {
            Some(entry) => Json(entry).into_response(),
            None => error(StatusCode::NOT_FOUND, "audit_entry_not_found", "Audit log entry not found"),
        },
        Err(e) => internal_error_response("Failed to get an audit log entry", &e),
    }
}

/// GET /v1/logs/{id}/artifact — Retrieve the stored artifact for a request log.
/// Live: `curl http://localhost:4000/v1/logs/{id}/artifact -H "Authorization: Bearer sk_live_..."`
#[utoipa::path(
    get,
    path = "/v1/logs/{id}/artifact",
    params(("id" = String, Path, description = "Request log / generation ID")),
    responses(
        (status = 200, description = "Stored request/response artifact", body = crate::types::RequestArtifact),
        (status = 403, description = "`forbidden_permission`: somebody else asked for it, and the caller may read only their own (a Member, a Viewer, a key that acts for one). `no_active_org`: the caller acts in no organization", body = ErrorResponse),
        (status = 404, description = "`artifact_not_found`: none by that id in the caller's organization or, for an API key, in its application (unless that one's owner scope is `org`)", body = ErrorResponse),
    ),
    tag = "Dashboard"
)]
pub async fn get_log_artifact(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
    ApiPath(id): ApiPath<String>,
) -> impl IntoResponse {
    // Tenant scope: require an active org.
    let Some(ctx) = key_ctx.as_ref().filter(|c| c.org_id.is_some()) else { return no_active_org_response() };
    match state.db.get_request_artifact(&id).await {
        Ok(Some(mut artifact)) => {
            // Cross-tenant isolation, fail-closed: the artifact must explicitly
            // belong to the caller's org. A missing org_id is NOT treated as
            // "visible to everyone" (which would leak any un-scoped artifact);
            // return 404 (same as not-found — don't reveal existence).
            let logged =
                FileOwner { generation_id: artifact.request_id.clone(), key_id: None, app_id: artifact.app_id.clone(), org_id: artifact.org_id.clone() };
            if !may_know_of(&state, ctx, &logged).await {
                return error(StatusCode::NOT_FOUND, "artifact_not_found", "Artifact not found");
            }
            // The read rule of `GET /v1/generations/{id}`: a person holding
            // only `generation:read:own` reads what they made. A request that
            // made no generation (one that failed) has its log row to say so.
            let row = match state.db.get_generation(&artifact.request_id).await {
                Ok(row) => row,
                Err(e) => return internal_error_response("Failed to get an artifact's generation", &e),
            };
            let own = match listed_makers(key_ctx.as_ref(), Permission::GenerationReadAny, Permission::GenerationReadOwn) {
                Err(resp) => return resp,
                Ok(None) => Ok(true),
                Ok(Some(user_id)) if row.is_some() => state.db.generation_made_by(&artifact.request_id, user_id).await,
                Ok(Some(user_id)) => state.db.request_made_by(&artifact.request_id, user_id).await,
            };
            match own {
                Ok(true) => {}
                Ok(false) => return somebody_elses(Permission::GenerationReadAny.as_str()),
                Err(e) => return internal_error_response("Failed to check whose an artifact is", &e),
            }
            // With no row (its write failed), the key that made it is unknown, so
            // of the keys only one that passes the owner scope without one does.
            let owner = row.as_ref().map_or(logged, FileOwner::of);
            // The file it names went with the generation's others.
            if artifact.output_kind == "url" && row.as_ref().is_some_and(|gen| gen.files_deleted_at.is_some()) {
                (artifact.output_kind, artifact.output_value) = ("deleted".to_string(), None);
            }
            // An output kept by URL goes out as the app's access mode says,
            // like the generation it belongs to (`docs/storage-access.md`).
            if let (true, Some(stored)) = (artifact.output_kind == "url", artifact.output_value.clone()) {
                let index = row.as_ref().and_then(|gen| generation_assets(gen).iter().position(|a| a.url == stored));
                let presenter = presenter_for(&state, key_ctx.as_ref(), &owner).await;
                artifact.output_value = Some(presenter.url(index, &stored).await.0);
            }
            // An image the log keeps inline (base64) goes out as the file route
            // hands that file out. Where the app keeps files to their owners
            // (`signed`, `private`), a caller outside the owner scope gets the
            // route, which refuses it, never the bytes.
            if artifact.output_kind == "b64" && artifact.output_value.is_some() {
                let policy = crate::access::policy_for(&state, owner.app_id.as_deref()).await;
                if policy.mode != crate::access::AccessMode::Public && !crate::access::present::in_owner_scope(policy.owner_scope, key_ctx.as_ref(), &owner) {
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
            Json(artifact).into_response()
        }
        Ok(None) => error(StatusCode::NOT_FOUND, "artifact_not_found", "Artifact not found"),
        Err(e) => internal_error_response("Failed to get request artifact", &e),
    }
}
