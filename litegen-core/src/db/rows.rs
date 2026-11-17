use chrono::{DateTime, Utc};
use uuid::Uuid;

use crate::types::*;

/// Full column list for api_keys selects — avoids repetition.
pub(super) const API_KEY_COLS: &str = "id, name, key_hash, key_prefix, created_at, expires_at, is_active, \
    token_quota, tokens_used, rpm_limit, scopes, webhook_url, owner_user_id, org_id, app_id, public_id";

/// Full column list for request_logs selects — shared across backends.
pub(crate) const REQUEST_LOG_COLS: &str =
    "id, model, provider, status, media_type, cost_usd, latency_ms, error, metadata, created_at, cache_hit";

// ─── Row Types (shared with Postgres via FromRow) ───────────────────────────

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
    pub rpm_limit: Option<i32>,
    pub scopes: String,
    pub webhook_url: Option<String>,
    pub owner_user_id: Option<String>,
    pub org_id: Option<String>,
    pub app_id: Option<String>,
    pub public_id: Option<String>,
}

#[derive(sqlx::FromRow)]
pub(crate) struct ModelUsageRow {
    pub model: String,
    pub requests: i64,
    pub cost_usd: f64,
    pub avg_latency_ms: f64,
}

#[derive(sqlx::FromRow)]
pub(crate) struct ProviderUsageRow {
    pub provider: String,
    pub requests: i64,
    pub failures: i64,
    pub cost_usd: f64,
    pub avg_latency_ms: f64,
}

// ─── Shared conversion helpers ──────────────────────────────────────────────

pub(crate) fn request_log_from_row(r: RequestLogRow) -> RequestLog {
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
        rpm_limit: r.rpm_limit.map(|v| v as u32),
        scopes: r.scopes,
        webhook_url: r.webhook_url,
        owner_user_id: r.owner_user_id,
        org_id: r.org_id,
        app_id: r.app_id,
        public_id: r.public_id,
    }
}

pub(crate) fn build_proxy_stats(
    totals: (i64, i64, i64, f64, f64),
    model_stats: Vec<ModelUsageRow>,
    provider_stats: Vec<ProviderUsageRow>,
    rpm: i64,
    latency_percentiles: LatencyPercentiles,
) -> ProxyStats {
    ProxyStats {
        total_requests: totals.0 as u64,
        successful_requests: totals.1 as u64,
        failed_requests: totals.2 as u64,
        total_cost_usd: totals.3,
        avg_latency_ms: totals.4,
        requests_per_minute: rpm as f64,
        models_used: model_stats
            .into_iter()
            .map(|r| ModelUsageStat {
                model: r.model,
                requests: r.requests as u64,
                cost_usd: r.cost_usd,
                avg_latency_ms: r.avg_latency_ms,
            })
            .collect(),
        providers_used: provider_stats
            .into_iter()
            .map(|r| ProviderUsageStat {
                provider: r.provider,
                requests: r.requests as u64,
                failures: r.failures as u64,
                cost_usd: r.cost_usd,
                avg_latency_ms: r.avg_latency_ms,
            })
            .collect(),
        latency_percentiles,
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
        files_deleted_at: r.files_deleted_at,
        files_deleted_reason: r.files_deleted_reason,
    }
}

// ─── Audit Log row type ──────────────────────────────────────────────────────

#[derive(sqlx::FromRow)]
pub(crate) struct AuditLogRow {
    pub id: String,
    pub actor_key_id: Option<String>,
    pub actor_label: String,
    pub action: String,
    pub target_type: String,
    pub target_id: String,
    pub before_json: Option<String>,
    pub after_json: Option<String>,
    pub created_at: DateTime<Utc>,
    pub org_id: Option<String>,
}

pub(crate) fn audit_log_from_row(r: AuditLogRow) -> AuditLogEntry {
    AuditLogEntry {
        id: r.id,
        actor_key_id: r.actor_key_id,
        actor_label: r.actor_label,
        action: r.action,
        target_type: r.target_type,
        target_id: r.target_id,
        before_json: r.before_json,
        after_json: r.after_json,
        created_at: r.created_at,
        org_id: r.org_id,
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
    pub payload_json: String,
    pub created_at: DateTime<Utc>,
    pub delivery_id: Option<String>,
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
        payload_json: r.payload_json,
        created_at: r.created_at,
        delivery_id: r.delivery_id,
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
}

impl From<OutboxClaimRow> for crate::db::OutboxDelivery {
    fn from(r: OutboxClaimRow) -> Self {
        Self { id: r.id, generation_id: r.generation_id, key_id: r.key_id, org_id: r.org_id, attempts: r.attempts, redelivered: r.redelivered }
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
    pub attempts: i32,
}

impl From<TenantFileDeletionRow> for crate::db::TenantFileDeletion {
    fn from(r: TenantFileDeletionRow) -> Self {
        Self { id: r.id, scope: r.scope, tenant_id: r.tenant_id, generation_id: r.generation_id, url: r.url, attempts: r.attempts }
    }
}

/// How many file deletions one insert records: four bound values each, well
/// under either backend's limit on a statement's.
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

/// A key and what the joined `users`/`organization_members` rows say about
/// its maker (both NULL when nothing matched).
#[derive(sqlx::FromRow)]
pub(crate) struct ApiKeyOwnerRow {
    #[sqlx(flatten)]
    pub key: ApiKeyRow,
    pub owner_active: Option<bool>,
    pub owner_role: Option<String>,
}

pub(crate) fn api_key_owner_from_row(r: ApiKeyOwnerRow) -> (ApiKey, crate::db::KeyOwner) {
    let owner = crate::db::traits::key_owner_of(r.key.owner_user_id.as_deref(), r.owner_active, r.owner_role.as_deref());
    (api_key_from_row(r.key), owner)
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
        })),
        _ => None,
    };
    (session_from_row(r.session), user)
}

/// A generation's app, then that app's `app_file_access` row (all NULL when
/// it has none).
pub(crate) const GENERATION_ACCESS_COLS: &str = "g.app_id AS g_app_id, a.app_id, a.mode, a.owner_scope, \
    a.signed_url_ttl_seconds, a.keep_outputs, a.retention_days, a.signed_links, a.updated_at";

#[derive(sqlx::FromRow)]
pub(crate) struct GenerationAccessRow {
    pub g_app_id: Option<String>,
    pub app_id: Option<String>,
    pub mode: Option<String>,
    pub owner_scope: Option<String>,
    pub signed_url_ttl_seconds: Option<i64>,
    pub keep_outputs: Option<bool>,
    pub retention_days: Option<i64>,
    pub signed_links: Option<String>,
    pub updated_at: Option<DateTime<Utc>>,
}

pub(crate) fn generation_access_from_row(r: GenerationAccessRow) -> (Option<String>, Option<crate::types::AppFileAccessRow>) {
    let access = match (r.app_id, r.updated_at) {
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
    (r.g_app_id, access)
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

pub(crate) fn provider_credential_from_row(r: ProviderCredentialRow) -> ProviderCredentialInfo {
    ProviderCredentialInfo {
        provider: r.provider,
        display_hint: r.display_hint,
        created_at: r.created_at,
    }
}
