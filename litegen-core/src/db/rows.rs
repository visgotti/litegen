use chrono::{DateTime, Utc};
use uuid::Uuid;

use super::listed::{names, texts, Listed};
use crate::types::*;

/// Full column list for api_keys selects — avoids repetition.
pub(super) const API_KEY_COLS: &str = "id, name, key_hash, key_prefix, created_at, expires_at, is_active, \
    token_quota, tokens_used, rpm_limit, scopes, webhook_url, owner_user_id, org_id, app_id, public_id, revoked_at";

/// Full column list for request_logs selects — shared across backends.
pub(crate) const REQUEST_LOG_COLS: &str =
    "id, model, provider, status, media_type, cost_usd, latency_ms, error, metadata, created_at, cache_hit, key_id, user_id, end_user";

/// Full column list for generations selects.
pub(crate) const GENERATION_COLS: &str = "id, key_id, model, provider, media_type, status, progress, \
    provider_job_id, result_url, error_message, cost_usd, created_at, completed_at, metadata, \
    org_id, app_id, files_deleted_at, files_deleted_reason, files_left";

/// What a list has of each of its rows: what the row reads as, and the names of
/// what the list cut in it.
macro_rules! listed_rows {
    ($($name:ident: $row:ty => $from:path => $made:ty;)+) => {$(
        pub(crate) fn $name(mut r: $row) -> Listed<$made> {
            let left_out = names(r.left_out.take());
            Listed { row: $from(r), left_out }
        }
    )+};
}
listed_rows! {
    listed_user: UserRow => user_from_row => User;
    listed_invitation: InvitationRow => invitation_from_row => Invitation;
    listed_application: ApplicationRow => application_from_row => Application;
    listed_org_member: OrgMemberRow => org_member_from_row => OrganizationMember;
}

/// An API key, as [`listed_rows!`] has a row, and when it was used last.
pub(crate) fn listed_api_key(mut r: ApiKeyRow) -> ListedApiKey {
    let (left_out, last_used_at) = (names(r.left_out.take()), r.last_used_at);
    ListedApiKey { key: Listed { row: api_key_from_row(r), left_out }, last_used_at }
}

/// An organization, as [`listed_rows!`] has a row, and the person's role in it.
pub(crate) fn listed_org_with_role(mut r: OrgWithRoleRow) -> (Listed<Organization>, Role) {
    let left_out = names(r.left_out.take());
    let (row, role) = org_with_role_from_row(r);
    (Listed { row, left_out }, role)
}

// ─── What litegen reads of many jobs for itself ─────────────────────────────

/// A generation's `metadata` without what was asked for (`request`), which is
/// most of a large row, as each database takes it out. It does so only where the
/// row is large ([`MOST_LISTED`](super::listed::MOST_LISTED)): one that Postgres
/// couldn't read as JSON would fail the whole statement, and with it a poller's
/// claim, so it is handed as few of them as that needs. Of the others it is taken
/// out where they are read ([`unasked_from_row`]).
pub(crate) const SQLITE_UNASKED: &str =
    "CASE WHEN octet_length(metadata) > 16384 AND json_valid(metadata) THEN json_remove(metadata, '$.request') ELSE metadata END";
pub(crate) const PG_UNASKED: &str =
    "CASE WHEN octet_length(metadata) > 16384 AND left(metadata, 1) = '{' AND strpos(metadata, '\\u0000') = 0 THEN (metadata::jsonb - 'request')::text ELSE metadata END";

/// As much of a generation's `metadata` as says which files it has
/// ([`crate::store::kept_files`]), in the same way.
pub(crate) const SQLITE_FILES: &str = "CASE WHEN octet_length(metadata) > 16384 AND json_valid(metadata) \
    THEN json_object('assets', metadata -> '$.assets', 'keep_outputs', metadata -> '$.keep_outputs') ELSE metadata END";
pub(crate) const PG_FILES: &str = "CASE WHEN octet_length(metadata) > 16384 AND left(metadata, 1) = '{' AND strpos(metadata, '\\u0000') = 0 \
    THEN (SELECT jsonb_build_object('assets', doc -> 'assets', 'keep_outputs', doc -> 'keep_outputs')::text FROM (SELECT metadata::jsonb AS doc OFFSET 0) AS parsed) ELSE metadata END";

/// [`GENERATION_COLS`] with `metadata` read as `unasked`.
pub(crate) fn unasked_generation_cols(unasked: &str) -> String {
    GENERATION_COLS.replacen("metadata", &format!("{unasked} AS metadata"), 1)
}

/// Such a row: whoever asks for one gets none of the request, however small.
pub(crate) fn unasked_from_row(r: GenerationRow) -> Generation {
    let mut gen = generation_from_row(r);
    if let Some(metadata) = gen.metadata.as_mut().and_then(serde_json::Value::as_object_mut) {
        metadata.remove("request");
    }
    gen
}

/// A finished generation as the retention sweep reads it.
#[derive(sqlx::FromRow)]
pub(crate) struct FilesDueRow {
    pub id: String,
    pub app_id: Option<String>,
    pub result_url: Option<String>,
    pub metadata: Option<String>,
}

impl From<FilesDueRow> for crate::db::FilesDue {
    fn from(r: FilesDueRow) -> Self {
        let metadata = r.metadata.as_deref().and_then(|m| serde_json::from_str(m).ok());
        Self { files: crate::store::kept_files(r.result_url.as_deref(), metadata.as_ref()), id: r.id, app_id: r.app_id }
    }
}

/// The files a generation still names.
#[derive(sqlx::FromRow)]
pub(crate) struct FilesNamedRow {
    #[sqlx(flatten)]
    of: FilesDueRow,
    deleted: bool,
}

impl From<FilesNamedRow> for (String, Vec<crate::store::KeptFile>) {
    fn from(r: FilesNamedRow) -> Self {
        let gen = crate::db::FilesDue::from(r.of);
        (gen.id, if r.deleted { Vec::new() } else { gen.files })
    }
}

// ─── Row Types (shared with Postgres via FromRow) ───────────────────────────

texts! {
    RequestLogRow: error, metadata;
    GenerationRow: provider_job_id, result_url, error_message, metadata;
    AuditLogRow: before_json, after_json;
    WebhookDeliveryRow: response_body, error_message, payload_json;
}

#[derive(sqlx::FromRow)]
pub(crate) struct RequestLogRow {
    pub id: String,
    pub model: String,
    pub provider: String,
    pub status: String,
    pub media_type: String,
    pub cost_usd: f64,
    pub latency_ms: i64,
    pub error: Option<String>,
    pub metadata: Option<String>,
    pub created_at: DateTime<Utc>,
    /// Migration 036; false where a select leaves it out.
    #[sqlx(default)]
    pub cache_hit: bool,
    pub key_id: Option<String>,
    pub user_id: Option<String>,
    pub end_user: Option<String>,
    /// Joined with commas, which none of them holds.
    pub tags: Option<String>,
    /// What a list left out ([`super::listed`]).
    #[sqlx(default)]
    pub left_out: Option<String>,
}

#[derive(sqlx::FromRow)]
pub(crate) struct ApiKeyRow {
    pub id: String,
    pub name: String,
    pub key_hash: String,
    pub key_prefix: String,
    pub created_at: DateTime<Utc>,
    pub expires_at: Option<DateTime<Utc>>,
    pub is_active: bool,
    pub token_quota: Option<f64>,
    pub tokens_used: f64,
    pub rpm_limit: Option<RpmLimit>,
    pub scopes: String,
    pub webhook_url: Option<String>,
    pub owner_user_id: Option<String>,
    pub org_id: Option<String>,
    pub app_id: Option<String>,
    pub public_id: Option<String>,
    pub revoked_at: Option<DateTime<Utc>>,
    /// In a list alone.
    #[sqlx(default)]
    pub last_used_at: Option<DateTime<Utc>>,
    /// What a list cut ([`super::listed`]).
    #[sqlx(default)]
    pub left_out: Option<String>,
}

/// A key's requests per minute. SQLite's integers are 64 bits wide; Postgres's
/// `INTEGER` is 32, where a limit over 2,147,483,647 is the negative number of
/// the same bits. Either reads back as it was set.
pub(crate) struct RpmLimit(pub u32);

impl sqlx::Type<sqlx::Sqlite> for RpmLimit {
    fn type_info() -> sqlx::sqlite::SqliteTypeInfo {
        <i64 as sqlx::Type<sqlx::Sqlite>>::type_info()
    }
    fn compatible(ty: &sqlx::sqlite::SqliteTypeInfo) -> bool {
        <i64 as sqlx::Type<sqlx::Sqlite>>::compatible(ty)
    }
}

impl<'r> sqlx::Decode<'r, sqlx::Sqlite> for RpmLimit {
    fn decode(value: sqlx::sqlite::SqliteValueRef<'r>) -> Result<Self, sqlx::error::BoxDynError> {
        <i64 as sqlx::Decode<sqlx::Sqlite>>::decode(value).map(|v| Self(v as u32))
    }
}

impl sqlx::Type<sqlx::Postgres> for RpmLimit {
    fn type_info() -> sqlx::postgres::PgTypeInfo {
        <i32 as sqlx::Type<sqlx::Postgres>>::type_info()
    }
}

impl<'r> sqlx::Decode<'r, sqlx::Postgres> for RpmLimit {
    fn decode(value: sqlx::postgres::PgValueRef<'r>) -> Result<Self, sqlx::error::BoxDynError> {
        <i32 as sqlx::Decode<sqlx::Postgres>>::decode(value).map(|v| Self(v as u32))
    }
}

// ─── Shared conversion helpers ──────────────────────────────────────────────

/// `text` from outside (a vendor's failure, a webhook's reply, a prompt) as
/// both databases can store it: without U+0000, which Postgres's `text` can't
/// hold. There it would fail the whole statement, a job's end included.
pub(crate) fn storable(text: &str) -> std::borrow::Cow<'_, str> {
    if text.contains('\0') {
        text.replace('\0', "").into()
    } else {
        text.into()
    }
}

pub(crate) fn request_log_from_row(r: RequestLogRow) -> RequestLog {
    let mut tags: Vec<String> = r.tags.iter().flat_map(|tags| tags.split(',')).map(str::to_string).collect();
    tags.sort_unstable();
    RequestLog {
        id: r.id,
        model: r.model,
        provider: r.provider,
        status: parse_status(&r.status),
        media_type: parse_media_type(&r.media_type),
        cost_usd: r.cost_usd,
        latency_ms: r.latency_ms as u64,
        created_at: r.created_at,
        error: r.error,
        metadata: r
            .metadata
            .as_deref()
            .and_then(|s| serde_json::from_str(s).ok()),
        cache_hit: r.cache_hit,
        key_id: r.key_id,
        key_name: None,
        user_id: r.user_id,
        user_email: None,
        end_user: r.end_user,
        tags,
        left_out: names(r.left_out),
    }
}

pub(crate) fn api_key_from_row(r: ApiKeyRow) -> ApiKey {
    ApiKey {
        id: Uuid::parse_str(&r.id).unwrap_or_default(),
        name: r.name,
        key_hash: r.key_hash,
        key_prefix: r.key_prefix,
        created_at: r.created_at,
        expires_at: r.expires_at,
        is_active: r.is_active,
        token_quota: r.token_quota,
        tokens_used: r.tokens_used,
        rpm_limit: r.rpm_limit.map(|v| v.0),
        scopes: r.scopes,
        webhook_url: r.webhook_url,
        owner_user_id: r.owner_user_id,
        org_id: r.org_id,
        app_id: r.app_id,
        public_id: r.public_id,
        revoked_at: r.revoked_at,
    }
}

// ─── Generation row type ─────────────────────────────────────────────────────

#[derive(sqlx::FromRow)]
pub(crate) struct GenerationRow {
    pub id: String,
    pub key_id: Option<String>,
    pub model: String,
    pub provider: String,
    pub media_type: String,
    pub status: String,
    pub progress: i32,
    pub provider_job_id: Option<String>,
    pub result_url: Option<String>,
    pub error_message: Option<String>,
    pub cost_usd: f64,
    pub created_at: DateTime<Utc>,
    pub completed_at: Option<DateTime<Utc>>,
    pub metadata: Option<String>,
    pub org_id: Option<String>,
    pub app_id: Option<String>,
    pub files_deleted_at: Option<DateTime<Utc>>,
    pub files_deleted_reason: Option<String>,
    pub files_left: Option<i32>,
    /// What a list left out ([`super::listed`]).
    #[sqlx(default)]
    pub left_out: Option<String>,
}

pub(crate) fn generation_from_row(r: GenerationRow) -> Generation {
    Generation {
        id: r.id,
        key_id: r.key_id.as_deref().and_then(|s| Uuid::parse_str(s).ok()),
        model: r.model,
        provider: r.provider,
        media_type: r.media_type,
        status: parse_status(&r.status),
        progress: r.progress,
        provider_job_id: r.provider_job_id,
        result_url: r.result_url,
        error_message: r.error_message,
        cost_usd: r.cost_usd,
        created_at: r.created_at,
        completed_at: r.completed_at,
        metadata: r.metadata.as_deref().and_then(|s| serde_json::from_str(s).ok()),
        org_id: r.org_id,
        app_id: r.app_id,
        // By what holds for its app now: whoever hands the row out says it.
        files_kept_until: None,
        files_deleted_at: r.files_deleted_at,
        files_deleted_reason: r.files_deleted_reason,
        files_left: r.files_left.map(|n| n as u32),
        left_out: names(r.left_out),
    }
}

// ─── Audit Log row type ──────────────────────────────────────────────────────

#[derive(sqlx::FromRow)]
pub(crate) struct AuditLogRow {
    pub id: String,
    pub actor_key_id: Option<String>,
    pub actor_user_id: Option<String>,
    pub actor_label: String,
    pub action: String,
    pub target_type: String,
    pub target_id: String,
    pub before_json: Option<String>,
    pub after_json: Option<String>,
    pub created_at: DateTime<Utc>,
    pub org_id: Option<String>,
    /// What a list left out ([`super::listed`]).
    #[sqlx(default)]
    pub left_out: Option<String>,
}

pub(crate) fn audit_log_from_row(r: AuditLogRow) -> AuditLogEntry {
    AuditLogEntry {
        id: r.id,
        actor_key_id: r.actor_key_id,
        actor_user_id: r.actor_user_id,
        actor_label: r.actor_label,
        action: r.action,
        target_type: r.target_type,
        target_id: r.target_id,
        before_json: r.before_json,
        after_json: r.after_json,
        created_at: r.created_at,
        org_id: r.org_id,
        left_out: names(r.left_out),
    }
}

// ─── Webhook Delivery row type ───────────────────────────────────────────────

#[derive(sqlx::FromRow)]
pub(crate) struct WebhookDeliveryRow {
    pub id: String,
    pub key_id: String,
    pub generation_id: String,
    pub url: String,
    pub attempt_number: i32,
    pub status_code: Option<i32>,
    pub success: i32,
    pub response_body: Option<String>,
    pub error_message: Option<String>,
    pub payload_json: Option<String>,
    pub created_at: DateTime<Utc>,
    pub delivery_id: Option<String>,
    /// What a list left out ([`super::listed`]).
    #[sqlx(default)]
    pub left_out: Option<String>,
}

pub(crate) fn webhook_delivery_from_row(r: WebhookDeliveryRow) -> WebhookDelivery {
    WebhookDelivery {
        id: r.id,
        key_id: r.key_id,
        generation_id: r.generation_id,
        url: r.url,
        attempt_number: r.attempt_number,
        status_code: r.status_code,
        success: r.success != 0,
        response_body: r.response_body,
        error_message: r.error_message,
        payload_json: r.payload_json.unwrap_or_default(),
        created_at: r.created_at,
        delivery_id: r.delivery_id,
        left_out: names(r.left_out),
    }
}

// ─── Webhook outbox row types (migration 029) ────────────────────────────────

/// A `webhook_outbox` row's columns, as both backends select them.
pub(crate) const WEBHOOK_OUTBOX_COLS: &str = "id, generation_id, key_id, org_id, app_id, status, attempts, next_attempt_at, \
    claimed_by, claimed_until, last_status_code, last_error, payload_json, created_at, finished_at, redelivered_at";

#[derive(sqlx::FromRow)]
pub(crate) struct WebhookOutboxRow {
    pub id: String,
    pub generation_id: String,
    pub key_id: String,
    pub org_id: Option<String>,
    pub app_id: Option<String>,
    pub status: String,
    pub attempts: i32,
    pub next_attempt_at: DateTime<Utc>,
    pub claimed_by: Option<String>,
    pub claimed_until: Option<DateTime<Utc>>,
    pub last_status_code: Option<i32>,
    pub last_error: Option<String>,
    pub payload_json: Option<String>,
    pub created_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
    pub redelivered_at: Option<DateTime<Utc>>,
}

pub(crate) fn webhook_outbox_from_row(r: WebhookOutboxRow) -> crate::db::OutboxRecord {
    crate::db::OutboxRecord {
        id: r.id,
        generation_id: r.generation_id,
        key_id: r.key_id,
        org_id: r.org_id,
        app_id: r.app_id,
        status: r.status,
        attempts: r.attempts,
        next_attempt_at: r.next_attempt_at,
        claimed_by: r.claimed_by,
        claimed_until: r.claimed_until,
        last_status_code: r.last_status_code,
        last_error: r.last_error,
        payload_json: r.payload_json,
        created_at: r.created_at,
        finished_at: r.finished_at,
        redelivered_at: r.redelivered_at,
    }
}

/// A delivery a claim took: the columns its `RETURNING` lists.
#[derive(sqlx::FromRow)]
pub(crate) struct OutboxClaimRow {
    pub id: String,
    pub generation_id: String,
    pub key_id: String,
    pub org_id: Option<String>,
    pub attempts: i32,
    pub redelivered: bool,
    pub event: Option<String>,
    /// The payload, for an alert only: a job's is built when it is sent.
    pub alert_json: Option<String>,
}

impl From<OutboxClaimRow> for crate::db::OutboxDelivery {
    fn from(r: OutboxClaimRow) -> Self {
        let alert = r.event.map(|event| crate::db::OutboxAlert { event, payload_json: r.alert_json.unwrap_or_default() });
        Self { id: r.id, generation_id: r.generation_id, key_id: r.key_id, org_id: r.org_id, attempts: r.attempts, redelivered: r.redelivered, alert }
    }
}

/// A file deletion a claim took (migration 031): the columns its `RETURNING`
/// lists, on both backends.
#[derive(sqlx::FromRow)]
pub(crate) struct TenantFileDeletionRow {
    pub id: i64,
    pub scope: String,
    pub tenant_id: String,
    pub generation_id: String,
    pub url: String,
    pub store: Option<String>,
    pub object_key: Option<String>,
    pub attempts: i32,
}

/// What a [`TenantFileDeletionRow`] reads.
pub(crate) const TENANT_FILE_DELETION_COLS: &str = "id, scope, tenant_id, generation_id, url, store, object_key, attempts";

impl From<TenantFileDeletionRow> for crate::db::TenantFileDeletion {
    fn from(r: TenantFileDeletionRow) -> Self {
        Self {
            id: r.id,
            scope: r.scope,
            tenant_id: r.tenant_id,
            generation_id: r.generation_id,
            url: r.url,
            store: r.store,
            object_key: r.object_key,
            attempts: r.attempts,
        }
    }
}

/// The files litegen kept for a generation whose row is going, unless they are
/// deleted already, each with its generation's id.
pub(crate) fn files_of(id: &str, result_url: Option<&str>, metadata: Option<&str>) -> Vec<(String, crate::store::KeptFile)> {
    let metadata = metadata.and_then(|m| serde_json::from_str(m).ok());
    crate::store::kept_files(result_url, metadata.as_ref()).into_iter().map(|file| (id.to_string(), file)).collect()
}

/// How many file deletions one insert records: seven bound values each at
/// most, well under either backend's limit on a statement's.
pub(crate) const TENANT_FILES_PER_INSERT: usize = 500;

// ─── Request Artifact row type ───────────────────────────────────────────────

#[derive(sqlx::FromRow)]
pub struct RequestArtifactRow {
    pub request_id: String,
    pub media_type: String,
    pub prompt: Option<String>,
    pub negative_prompt: Option<String>,
    pub params_json: Option<String>,
    pub refs_meta_json: Option<String>,
    pub output_kind: String,
    pub output_value: Option<String>,
    pub output_mime: Option<String>,
    pub output_truncated: bool,
    pub error_message: Option<String>,
    pub created_at: DateTime<Utc>,
    pub org_id: Option<String>,
    pub app_id: Option<String>,
}

pub fn artifact_from_row(r: RequestArtifactRow) -> RequestArtifact {
    RequestArtifact {
        request_id: r.request_id,
        media_type: r.media_type,
        prompt: r.prompt,
        negative_prompt: r.negative_prompt,
        params_json: r.params_json.as_deref().and_then(|s| serde_json::from_str(s).ok()),
        refs_meta_json: r.refs_meta_json.as_deref().and_then(|s| serde_json::from_str(s).ok()),
        output_kind: r.output_kind,
        output_value: r.output_value,
        output_mime: r.output_mime,
        output_truncated: r.output_truncated,
        error_message: r.error_message,
        created_at: r.created_at,
        org_id: r.org_id,
        app_id: r.app_id,
    }
}

fn parse_status(s: &str) -> GenerationStatus {
    match s {
        "completed" => GenerationStatus::Completed,
        "failed" => GenerationStatus::Failed,
        "processing" => GenerationStatus::Processing,
        "cancelled" => GenerationStatus::Cancelled,
        _ => GenerationStatus::Pending,
    }
}

fn parse_media_type(s: &str) -> MediaType {
    match s {
        "video" => MediaType::Video,
        "model3d" => MediaType::Model3d,
        _ => MediaType::Image,
    }
}

// ─── User row type ───────────────────────────────────────────────────────────

#[derive(sqlx::FromRow)]
pub(crate) struct UserRow {
    pub id: String,
    pub email: String,
    pub password_hash: Option<String>,
    pub role: String,
    pub oauth_github_id: Option<String>,
    pub oauth_google_id: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub last_login_at: Option<DateTime<Utc>>,
    pub is_active: bool,
    pub sign_in_epoch: i64,
    /// What a list cut ([`super::listed`]).
    #[sqlx(default)]
    pub left_out: Option<String>,
}

pub(crate) fn user_from_row(r: UserRow) -> User {
    User {
        id: r.id,
        email: r.email,
        password_hash: r.password_hash,
        role: Role::parse(&r.role).unwrap_or(Role::Viewer),
        oauth_github_id: r.oauth_github_id,
        oauth_google_id: r.oauth_google_id,
        created_at: r.created_at,
        updated_at: r.updated_at,
        last_login_at: r.last_login_at,
        is_active: r.is_active,
        sign_in_epoch: r.sign_in_epoch,
    }
}

// ─── Session row type ────────────────────────────────────────────────────────

#[derive(sqlx::FromRow)]
pub(crate) struct SessionRow {
    pub id: String,
    pub user_id: String,
    pub created_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    pub ip: Option<String>,
    pub user_agent: Option<String>,
    pub csrf_token: String,
}

pub(crate) fn session_from_row(r: SessionRow) -> Session {
    Session {
        id: r.id,
        user_id: r.user_id,
        created_at: r.created_at,
        expires_at: r.expires_at,
        ip: r.ip,
        user_agent: r.user_agent,
        csrf_token: r.csrf_token,
    }
}

// ─── One-statement auth reads (review 2026-11-11, P14), both backends ────────

/// [`API_KEY_COLS`] read from `api_keys k`: built once, not on every
/// authenticated request (payloads review #12).
pub(crate) fn key_cols_of_k() -> &'static str {
    static COLS: std::sync::LazyLock<String> =
        std::sync::LazyLock::new(|| API_KEY_COLS.split(',').map(|c| format!("k.{}", c.trim())).collect::<Vec<_>>().join(", "));
    &COLS
}

/// A key, what the joined `users`/`organization_members` rows say about its
/// maker (both NULL when nothing matched), and its organization's suspension.
#[derive(sqlx::FromRow)]
pub(crate) struct ApiKeyOwnerRow {
    #[sqlx(flatten)]
    pub key: ApiKeyRow,
    pub owner_active: Option<bool>,
    pub owner_role: Option<String>,
    pub suspended_at: Option<DateTime<Utc>>,
    pub suspended_reason: Option<String>,
}

pub(crate) fn api_key_owner_from_row(r: ApiKeyOwnerRow) -> crate::db::FoundKey {
    let owner = crate::db::traits::key_owner_of(r.key.owner_user_id.as_deref(), r.owner_active, r.owner_role.as_deref());
    crate::db::FoundKey { key: api_key_from_row(r.key), owner, suspended: suspension(r.suspended_at, r.suspended_reason) }
}

/// What an organization's row says of its suspension.
pub(crate) fn suspension(at: Option<DateTime<Utc>>, reason: Option<String>) -> Option<Suspension> {
    at.map(|at| Suspension { at, reason })
}

/// The session columns, then the user's as `u_*` (NULL when the user is gone).
pub(crate) const SESSION_USER_COLS: &str = "s.id, s.user_id, s.created_at, s.expires_at, s.ip, s.user_agent, s.csrf_token, \
    u.id AS u_id, u.email AS u_email, u.password_hash AS u_password_hash, u.role AS u_role, \
    u.oauth_github_id AS u_oauth_github_id, u.oauth_google_id AS u_oauth_google_id, u.created_at AS u_created_at, \
    u.updated_at AS u_updated_at, u.last_login_at AS u_last_login_at, u.is_active AS u_is_active, \
    u.sign_in_epoch AS u_sign_in_epoch";

#[derive(sqlx::FromRow)]
pub(crate) struct SessionUserRow {
    #[sqlx(flatten)]
    pub session: SessionRow,
    pub u_id: Option<String>,
    pub u_email: Option<String>,
    pub u_password_hash: Option<String>,
    pub u_role: Option<String>,
    pub u_oauth_github_id: Option<String>,
    pub u_oauth_google_id: Option<String>,
    pub u_created_at: Option<DateTime<Utc>>,
    pub u_updated_at: Option<DateTime<Utc>>,
    pub u_last_login_at: Option<DateTime<Utc>>,
    pub u_is_active: Option<bool>,
    pub u_sign_in_epoch: Option<i64>,
}

pub(crate) fn session_user_from_row(r: SessionUserRow) -> (Session, Option<User>) {
    let user = match (r.u_id, r.u_email, r.u_role, r.u_created_at, r.u_updated_at, r.u_is_active) {
        (Some(id), Some(email), Some(role), Some(created_at), Some(updated_at), Some(is_active)) => Some(user_from_row(UserRow {
            id,
            email,
            password_hash: r.u_password_hash,
            role,
            oauth_github_id: r.u_oauth_github_id,
            oauth_google_id: r.u_oauth_google_id,
            created_at,
            updated_at,
            last_login_at: r.u_last_login_at,
            is_active,
            sign_in_epoch: r.u_sign_in_epoch.unwrap_or(0),
            left_out: None,
        })),
        _ => None,
    };
    (session_from_row(r.session), user)
}

/// A generation's app and what says which files it has, then that app's
/// `app_file_access` row (all NULL when it has none).
pub(crate) const GENERATION_ACCESS_COLS: &str = "g.app_id AS g_app_id, g.files_deleted_at, g.result_url, g.metadata, \
    a.app_id, a.mode, a.owner_scope, \
    a.signed_url_ttl_seconds, a.keep_outputs, a.retention_days, a.signed_links, a.updated_at";

#[derive(sqlx::FromRow)]
pub(crate) struct GenerationAccessRow {
    pub g_app_id: Option<String>,
    pub files_deleted_at: Option<DateTime<Utc>>,
    pub result_url: Option<String>,
    pub metadata: Option<String>,
    pub app_id: Option<String>,
    pub mode: Option<String>,
    pub owner_scope: Option<String>,
    pub signed_url_ttl_seconds: Option<i64>,
    pub keep_outputs: Option<bool>,
    pub retention_days: Option<i64>,
    pub signed_links: Option<String>,
    pub updated_at: Option<DateTime<Utc>>,
}

pub(crate) fn generation_access_from_row(r: GenerationAccessRow) -> crate::db::FileAccess {
    let metadata = r.metadata.as_deref().and_then(|m| serde_json::from_str(m).ok());
    let files = if r.files_deleted_at.is_some() { Vec::new() } else { crate::store::kept_files(r.result_url.as_deref(), metadata.as_ref()) };
    let settings = match (r.app_id, r.updated_at) {
        (Some(app_id), Some(updated_at)) => Some(crate::types::AppFileAccessRow {
            app_id,
            mode: r.mode,
            owner_scope: r.owner_scope,
            signed_url_ttl_seconds: r.signed_url_ttl_seconds,
            keep_outputs: r.keep_outputs,
            retention_days: r.retention_days,
            signed_links: r.signed_links,
            updated_at,
        }),
        _ => None,
    };
    crate::db::FileAccess { app_id: r.g_app_id, settings, files }
}

// ─── Invitation row type ─────────────────────────────────────────────────────

#[derive(sqlx::FromRow)]
pub(crate) struct InvitationRow {
    pub id: String,
    pub email: String,
    pub role: String,
    pub token: String,
    pub invited_by: Option<String>,
    pub org_id: Option<String>,
    pub expires_at: DateTime<Utc>,
    pub used_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    /// What a list cut ([`super::listed`]).
    #[sqlx(default)]
    pub left_out: Option<String>,
}

pub(crate) fn invitation_from_row(r: InvitationRow) -> Invitation {
    Invitation {
        id: r.id,
        email: r.email,
        role: Role::parse(&r.role).unwrap_or(Role::Viewer),
        token: r.token,
        invited_by: r.invited_by,
        org_id: r
            .org_id
            .unwrap_or_else(|| crate::api::middleware::DEFAULT_ORG_ID.to_string()),
        expires_at: r.expires_at,
        used_at: r.used_at,
        created_at: r.created_at,
    }
}

// ─── PasswordReset row type ──────────────────────────────────────────────────

#[derive(sqlx::FromRow)]
pub(crate) struct PasswordResetRow {
    pub token: String,
    pub user_id: String,
    pub expires_at: DateTime<Utc>,
    pub used_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub issued_by: Option<String>,
}

pub(crate) fn password_reset_from_row(r: PasswordResetRow) -> PasswordReset {
    PasswordReset {
        token: r.token,
        user_id: r.user_id,
        expires_at: r.expires_at,
        used_at: r.used_at,
        created_at: r.created_at,
        issued_by: r.issued_by,
    }
}

// ─── Tenancy row types (shared with Postgres via FromRow) ────────────────────

#[derive(sqlx::FromRow)]
pub(crate) struct OrganizationRow {
    pub id: String,
    pub name: String,
    pub slug: String,
    pub plan: String,
    pub status: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

pub(crate) fn organization_from_row(r: OrganizationRow) -> Organization {
    Organization {
        id: r.id,
        name: r.name,
        slug: r.slug,
        plan: r.plan,
        status: r.status,
        created_at: r.created_at,
        updated_at: r.updated_at,
    }
}

/// Organization row joined with the caller's membership role.
#[derive(sqlx::FromRow)]
pub(crate) struct OrgWithRoleRow {
    pub id: String,
    pub name: String,
    pub slug: String,
    pub plan: String,
    pub status: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub role: String,
    /// What a list cut ([`super::listed`]).
    #[sqlx(default)]
    pub left_out: Option<String>,
}

pub(crate) fn org_with_role_from_row(r: OrgWithRoleRow) -> (Organization, Role) {
    let role = Role::parse(&r.role).unwrap_or(Role::Viewer);
    (
        Organization {
            id: r.id,
            name: r.name,
            slug: r.slug,
            plan: r.plan,
            status: r.status,
            created_at: r.created_at,
            updated_at: r.updated_at,
        },
        role,
    )
}

#[derive(sqlx::FromRow)]
pub(crate) struct ApplicationRow {
    pub id: String,
    pub org_id: String,
    pub name: String,
    pub slug: String,
    pub status: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    /// What a list cut ([`super::listed`]).
    #[sqlx(default)]
    pub left_out: Option<String>,
}

pub(crate) fn application_from_row(r: ApplicationRow) -> Application {
    Application {
        id: r.id,
        org_id: r.org_id,
        name: r.name,
        slug: r.slug,
        status: r.status,
        created_at: r.created_at,
        updated_at: r.updated_at,
    }
}

#[derive(sqlx::FromRow)]
pub(crate) struct OrgMemberRow {
    pub org_id: String,
    pub user_id: String,
    pub email: String,
    pub role: String,
    pub created_at: DateTime<Utc>,
    /// What a list cut ([`super::listed`]).
    #[sqlx(default)]
    pub left_out: Option<String>,
}

pub(crate) fn org_member_from_row(r: OrgMemberRow) -> OrganizationMember {
    OrganizationMember {
        org_id: r.org_id,
        user_id: r.user_id,
        email: r.email,
        role: Role::parse(&r.role).unwrap_or(Role::Viewer),
        created_at: r.created_at,
    }
}

#[derive(sqlx::FromRow)]
pub(crate) struct ProviderCredentialRow {
    pub provider: String,
    pub display_hint: Option<String>,
    pub created_at: DateTime<Utc>,
}

/// Without its settings, which are sealed with the keys: whoever holds the
/// secrets key adds them.
pub(crate) fn provider_credential_from_row(r: ProviderCredentialRow) -> ProviderCredentialInfo {
    ProviderCredentialInfo {
        provider: r.provider,
        display_hint: r.display_hint,
        created_at: r.created_at,
        settings: Default::default(),
    }
}

/// Deletes the artifacts of the request log that `rows` picks, as many at once as the parameter `most` says. While one of the
/// next holds a picture itself it is a tenth as many: earlier versions copied up to 2 MiB of it there, where a request now
/// leaves a link.
pub(super) fn delete_artifacts(rows: &str, most: &str) -> String {
    let most = format!("CAST({most} AS BIGINT)");
    format!(
        "DELETE FROM request_artifacts WHERE request_id IN (SELECT request_id FROM request_artifacts WHERE {rows} LIMIT \
             CASE WHEN EXISTS (SELECT 1 FROM (SELECT output_kind FROM request_artifacts WHERE {rows} LIMIT {most}) AS next WHERE output_kind = 'b64') \
             THEN ({most} + 9) / 10 ELSE {most} END)"
    )
}

/// Whether [`delete_artifacts`] deleted as many as it may at once, so that there may be more.
pub(crate) fn more_artifacts(deleted: u64, most: u32) -> bool {
    most > 0 && deleted >= u64::from(most.div_ceil(10))
}
