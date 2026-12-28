//! Wire and storage types for the management API (budgets/limits, end users,
//! spend reports, runtime models, provider configs, gateway settings).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use super::budget::DefaultBudget;
use crate::types::free_json::FreeJson;
use crate::types::{ApiKey, KeyStatus, Listed, ListedApiKey};

// ─── Limits / budgets ────────────────────────────────────────────────────────

/// Whose limits a row holds. `org_cap` is what the gateway's operator lets an
/// organization use: its people can read it, and only the operator can change
/// it (`/v1/admin/orgs/{id}/limits`). Its budget counts only what runs on the
/// gateway's own vendor keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum EntityType {
    Key,
    Org,
    OrgCap,
    App,
    Member,
    EndUser,
}

impl EntityType {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Key => "key",
            Self::Org => "org",
            Self::OrgCap => "org_cap",
            Self::App => "app",
            Self::Member => "member",
            Self::EndUser => "end_user",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "key" => Some(Self::Key),
            "org" => Some(Self::Org),
            "org_cap" => Some(Self::OrgCap),
            "app" => Some(Self::App),
            "member" => Some(Self::Member),
            "end_user" => Some(Self::EndUser),
            _ => None,
        }
    }
}

/// Stored id of a member limits row: one user inside one org.
pub fn member_entity_id(org_id: &str, user_id: &str) -> String {
    format!("{org_id}:{user_id}")
}

/// Stored id of an end-user limits row: end-user ids are only unique per org.
pub fn end_user_entity_id(org_id: &str, end_user_id: &str) -> String {
    format!("{org_id}:{end_user_id}")
}

/// Budget and access limits for one key, org, app, org member or end user, or
/// what the gateway's operator lets an org use (`org_cap`).
///
/// `spend_usd` is the spend inside the current budget window. With a
/// `budget_duration` the window resets (spend back to 0) at `budget_reset_at`;
/// without one the budget is a lifetime cap.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, PartialEq)]
pub struct EntityLimits {
    pub entity_type: EntityType,
    /// Its id: an end user's is the name that the requests give it.
    pub entity_id: String,
    /// Owning org (None only for keys minted with no tenant).
    pub org_id: Option<String>,
    /// Hard cap in USD for the current window. Requests that would exceed it
    /// are refused with 402 `budget_exceeded`. Once it is used up, or has too
    /// little left for a request, a `budget.hard_limit_reached` audit entry says
    /// so and the gateway's alert webhook is told, once per window. A request
    /// that costs more than all of it is refused without. None = unlimited.
    pub max_budget_usd: Option<f64>,
    /// Alert threshold in USD. Crossing it records a `budget.soft_limit_reached`
    /// audit entry and fires the gateway's alert webhook once per window.
    pub soft_budget_usd: Option<f64>,
    /// Window length: `30s`, `30m`, `12h`, `30d`, `1w` or `1mo`. None = never resets.
    pub budget_duration: Option<String>,
    /// Spend inside the current window, including in-flight reservations.
    pub spend_usd: f64,
    /// When the current window ends and `spend_usd` resets.
    pub budget_reset_at: Option<DateTime<Utc>>,
    /// The day of the month the budget was set on, on which a window of months
    /// ends. litegen's own: `budget_reset_at` says when that is.
    #[serde(skip)]
    #[schema(ignore)]
    pub budget_day: Option<u32>,
    /// When the soft budget was crossed in the current window, if it was.
    pub soft_budget_alerted_at: Option<DateTime<Utc>>,
    /// When the hard budget was found spent in the current window, if it was.
    pub hard_budget_alerted_at: Option<DateTime<Utc>>,
    /// Model ids this principal may generate with. None = no restriction.
    pub allowed_models: Option<Vec<String>>,
    /// Concurrent in-flight generation cap. None = unlimited.
    pub max_parallel_requests: Option<u32>,
    /// Requests-per-minute cap. None = unlimited.
    pub rpm_limit: Option<u32>,
    /// Free-form JSON object for the caller's own bookkeeping.
    #[schema(value_type = Option<serde_json::Value>)]
    pub metadata: Option<FreeJson>,
    /// Whether nobody set these limits: the budget is the gateway's default for
    /// an organization (`org_cap`) or an end user, and changes with it, while
    /// the spend stays. Setting limits of its own ends that.
    #[serde(default)]
    pub follows_default: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    /// In a list, whom this row holds, by name: the key's, the application's or
    /// the organization's, the member's e-mail address, or the end user's alias,
    /// or else its id. Absent where there is nobody by that id any more, and
    /// where the caller may not read the name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entity_name: Option<String>,
    /// In a list, what isn't in this row, or not all of it, because it is large
    /// (these limits by themselves have it): `metadata` over 16 KiB, or for which
    /// a page of 4 MiB had no room, a `budget_duration` over 256 characters, which
    /// is cut, or `allowed_models` over 64 KiB, which then reads `[]`. Absent when
    /// nothing was left out.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left_out: Vec<String>,
}

/// Request body for `PUT …/limits`. A full replacement of the configurable
/// fields: an omitted field is cleared. Accumulated spend is kept unless
/// `budget_duration` changes, which starts a fresh window from now, with
/// nothing spent.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct LimitsInput {
    /// The budget, in USD. `null` is none. For an end user, and for what the
    /// gateway lets an organization use (`/v1/admin/orgs/{id}/limits`), say
    /// which: while the gateway has a default budget for them, a request that
    /// leaves this out is refused.
    #[serde(default, deserialize_with = "crate::types::patch_field", skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<f64>)]
    pub max_budget_usd: Option<Option<f64>>,
    /// Say so once the spend passes this, in USD: in the audit log and through
    /// the gateway's alert webhook, once a window. It stops nothing.
    #[serde(default)]
    pub soft_budget_usd: Option<f64>,
    /// How long the budget lasts before its spend counts from 0 again: `30s`,
    /// `30m`, `12h`, `30d`, `1w` or `1mo`. Without one it never does.
    #[serde(default)]
    #[schema(max_length = 256)]
    pub budget_duration: Option<String>,
    /// The only models it may generate with, by id. Without them, any.
    #[serde(default)]
    #[schema(max_length = 256)]
    pub allowed_models: Option<Vec<String>>,
    /// How many generations may run at once, at least 1. Without it, any number.
    #[serde(default)]
    pub max_parallel_requests: Option<u32>,
    /// Requests a minute, at least 1. Without it, any number.
    #[serde(default)]
    pub rpm_limit: Option<u32>,
    #[serde(default)]
    #[schema(schema_with = crate::types::free_json::notes)]
    pub metadata: Option<serde_json::Value>,
}

/// Response for `GET /v1/limits` (a page, newest first) and `GET
/// /v1/limits/me` (every row that applies to the caller, on one page, and what
/// limits it beside them).
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct LimitsListResponse {
    pub data: Vec<EntityLimits>,
    /// Rows on every page together.
    pub total: u64,
    pub page: u32,
    pub per_page: u32,
    pub total_pages: u32,
    /// `GET /v1/limits/me` alone: what the key that asks was given itself.
    /// Absent for anybody else, the master key included.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<KeyAllowance>,
    /// `GET /v1/limits/me` alone: who lets the caller generate with some models
    /// only, beside the `allowed_models` of a row: `org`, `app` or both. Empty
    /// when neither does. `GET /v1/models` lists the models that are left.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub models_restricted_by: Option<Vec<EntityType>>,
}

/// What a key was given itself, beside the limits set for it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct KeyAllowance {
    /// What it may spend in all its life, in USD. Null: any amount.
    pub token_quota: Option<f64>,
    /// What it has spent, in USD, and what its running requests may come to.
    pub tokens_used: f64,
    /// Requests a minute. Null: any number.
    pub rpm_limit: Option<u32>,
}

/// An organization, and what the gateway's operator lets it use.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OrgCapView {
    pub org_id: String,
    pub name: String,
    /// The operator's limits for it: its own, or the gateway's default
    /// (`follows_default`). Null when nothing holds it.
    pub limits: Option<EntityLimits>,
    /// Null unless you suspended it (`POST /v1/admin/orgs/{id}/suspend`).
    #[serde(default)]
    pub suspended: Option<crate::types::Suspension>,
    /// `name`, when it has more than 256 characters and is cut here. Absent
    /// otherwise.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left_out: Vec<String>,
}

/// Response for `GET /v1/admin/orgs/limits`: a page of the gateway's
/// organizations, newest first.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OrgCapListResponse {
    pub data: Vec<OrgCapView>,
    /// Organizations on every page together.
    pub total: u64,
    pub page: u32,
    pub per_page: u32,
    pub total_pages: u32,
}

// ─── API keys, as they are shown ─────────────────────────────────────────────

/// Full key detail for GET /v1/keys/{id} and PATCH /v1/keys/{id} responses.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ApiKeyDetail {
    pub id: Uuid,
    pub name: String,
    /// How its secret begins, to tell it by.
    pub key_prefix: String,
    pub created_at: DateTime<Utc>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<DateTime<Utc>>,
    /// False once it is blocked or revoked. `status` says which, and whether it has
    /// expired.
    pub is_active: bool,
    pub status: KeyStatus,
    /// When the key was revoked, which nothing undoes; `null` while it isn't.
    pub revoked_at: Option<DateTime<Utc>>,
    /// The most it may spend in its whole life, in USD, beside what `limits` say. Null: no such cap.
    pub token_quota: Option<f64>,
    /// What it has spent since it was made, in USD.
    pub tokens_used: f64,
    /// How many requests a minute it may make. Null: no limit.
    pub rpm_limit: Option<u32>,
    /// What it may do, separated by commas, such as `generate,read`.
    pub scopes: String,
    /// Where litegen reports its finished jobs. Null: nowhere.
    pub webhook_url: Option<String>,
    /// The limits set for it (`PUT /v1/keys/{id}/limits`), and what it has spent of their budget. Null: none. What its
    /// application, its organization and its owner may spend holds it too.
    #[serde(default)]
    #[schema(required = true)]
    pub limits: Option<EntityLimits>,
}

impl ApiKeyDetail {
    /// `k`, which `limits` hold.
    pub fn of(k: ApiKey, limits: Option<EntityLimits>) -> Self {
        Self {
            status: k.status(),
            id: k.id,
            name: k.name,
            key_prefix: k.key_prefix,
            created_at: k.created_at,
            expires_at: k.expires_at,
            is_active: k.is_active,
            revoked_at: k.revoked_at,
            token_quota: k.token_quota,
            tokens_used: k.tokens_used,
            rpm_limit: k.rpm_limit,
            scopes: k.scopes,
            webhook_url: k.webhook_url,
            limits,
        }
    }
}

/// Response for `POST /v1/keys/{id}/rotate`. Carries the freshly-minted secret,
/// which is returned exactly once (it is never persisted or shown again).
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct RotatedKeyResponse {
    pub id: Uuid,
    /// Public key id, e.g. "pk_live_…".
    pub public_id: String,
    /// The new secret, e.g. "sk_live_…". Shown only at rotation time.
    pub key: String,
    /// How the new secret begins, to tell the key by.
    pub prefix: String,
    pub name: String,
    /// CSV of scopes carried over from the rotated key.
    pub scopes: String,
    /// The most it may spend in its whole life, in USD, as before. Null: no such cap.
    pub token_quota: Option<f64>,
    /// How many requests a minute it may make, as before. Null: no limit.
    pub rpm_limit: Option<u32>,
    /// Where litegen reports its finished jobs, as before. Null: nowhere.
    pub webhook_url: Option<String>,
    pub expires_at: Option<DateTime<Utc>>,
    /// The limits set for it (`PUT /v1/keys/{id}/limits`), and what it has spent of their budget. Null: none. What its
    /// application, its organization and its owner may spend holds it too.
    #[serde(default)]
    #[schema(required = true)]
    pub limits: Option<EntityLimits>,
}

/// Whose key it is: whoever made it, or got its secret at its last rotation. It
/// ends with their membership.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct ApiKeyOwner {
    pub user_id: String,
    /// Null when they are no member of the organization any more, and the key
    /// has ended with that.
    #[schema(required = true)]
    pub email: Option<String>,
}

/// Public view of an API key (no hash).
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ApiKeyInfo {
    pub id: Uuid,
    pub name: String,
    /// How its secret begins, to tell it by.
    pub prefix: String,
    pub created_at: DateTime<Utc>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<DateTime<Utc>>,
    /// False once it is blocked or revoked. `status` says which, and whether it has
    /// expired.
    pub is_active: bool,
    pub status: KeyStatus,
    /// When the key was revoked, which nothing undoes; `null` while it isn't.
    pub revoked_at: Option<DateTime<Utc>>,
    /// The most it may spend in its whole life, in USD, beside what `limits` say. Null: no such cap.
    pub token_quota: Option<f64>,
    /// What it has spent since it was made, in USD.
    pub tokens_used: f64,
    /// How many requests a minute it may make. Null: no limit.
    pub rpm_limit: Option<u32>,
    /// What it may do, separated by commas, such as `generate,read`.
    pub scopes: String,
    /// Where litegen reports its finished jobs. Null: nowhere.
    pub webhook_url: Option<String>,
    /// The limits set for it (`PUT /v1/keys/{id}/limits`), and what it has spent of their budget. Null: none. What its
    /// application, its organization and its owner may spend holds it too.
    #[serde(default)]
    #[schema(required = true)]
    pub limits: Option<EntityLimits>,
    /// Its public id, such as `pk_live_…`: no secret.
    pub public_id: Option<String>,
    /// The application it works in.
    pub app_id: Option<String>,
    /// Null for a key that belongs to its organization: one made with the master
    /// key.
    #[serde(default)]
    #[schema(required = true)]
    pub owner: Option<ApiKeyOwner>,
    /// When a generation was last asked for with it, as far back as the request
    /// log goes. Null when none was. What only reads leaves no trace here.
    #[serde(default)]
    #[schema(required = true)]
    pub last_used_at: Option<DateTime<Utc>>,
    /// In a list, which texts of this row are cut because they are long: a
    /// `name` or `scopes` over 256 characters, a `webhook_url` over 2,048. They
    /// end in `…`, and `GET /v1/keys/{id}` has them whole. Absent when none is.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left_out: Vec<String>,
}

impl ApiKeyInfo {
    /// `k`, whose owner is `owner`, and which `limits` hold.
    pub fn of(ListedApiKey { key: Listed { row: k, left_out }, last_used_at }: ListedApiKey, owner: Option<ApiKeyOwner>, limits: Option<EntityLimits>) -> Self {
        Self {
            status: k.status(),
            id: k.id,
            name: k.name,
            prefix: k.key_prefix,
            created_at: k.created_at,
            expires_at: k.expires_at,
            is_active: k.is_active,
            revoked_at: k.revoked_at,
            token_quota: k.token_quota,
            tokens_used: k.tokens_used,
            rpm_limit: k.rpm_limit,
            scopes: k.scopes,
            webhook_url: k.webhook_url,
            limits,
            public_id: k.public_id,
            app_id: k.app_id,
            owner,
            last_used_at,
            left_out,
        }
    }
}

/// Response for `GET /v1/keys`.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ApiKeyListResponse {
    pub data: Vec<ApiKeyInfo>,
}

/// Response for `POST /v1/keys`.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ApiKeyCreatedResponse {
    pub id: Uuid,
    /// The secret, such as `sk_live_…`. Shown this once: litegen keeps only a hash
    /// of it.
    pub key: String,
    /// How the secret begins, to tell the key by.
    pub prefix: String,
    /// Its public id, such as `pk_live_…`: no secret.
    pub public_id: String,
    pub name: String,
    pub created_at: DateTime<Utc>,
    /// The most it may spend in its whole life, in USD, beside what `limits` say. Null: no such cap.
    pub token_quota: Option<f64>,
    /// How many requests a minute it may make. Null: no limit.
    pub rpm_limit: Option<u32>,
    /// What it may do, separated by commas, such as `generate,read`.
    pub scopes: String,
    /// The limits set for it (`PUT /v1/keys/{id}/limits`), and what it has spent of their budget. Null: none. What its
    /// application, its organization and its owner may spend holds it too.
    #[serde(default)]
    #[schema(required = true)]
    pub limits: Option<EntityLimits>,
}

// ─── End users ───────────────────────────────────────────────────────────────

/// An end user: a caller of the tenant's own product, identified per request by
/// the `x-litegen-end-user` header. Rows are created on first sight or through
/// the API.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, PartialEq)]
pub struct EndUser {
    pub id: String,
    pub org_id: String,
    pub alias: Option<String>,
    /// A blocked end user's requests are refused with 403 `end_user_blocked`.
    pub blocked: bool,
    #[schema(value_type = Option<serde_json::Value>)]
    pub metadata: Option<FreeJson>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    /// When its last request was, to the minute.
    pub last_seen_at: Option<DateTime<Utc>>,
    /// In a list, what isn't in this row, or not all of it: `metadata` over 16
    /// KiB, or for which a page of 4 MiB had no room, and an `alias` over 256
    /// characters, which is cut and ends in `…`. `GET /v1/end-users/{id}` has it.
    /// Absent when nothing was left out.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left_out: Vec<String>,
}

/// End user plus its limits, as returned by the end-user endpoints.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct EndUserView {
    #[serde(flatten)]
    pub end_user: EndUser,
    pub limits: Option<EntityLimits>,
}

/// Request body for `POST /v1/end-users`.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CreateEndUserRequest {
    /// Your own id for this customer: the one their requests name as the end user.
    #[schema(max_length = 256)]
    pub id: String,
    /// A name to tell them by.
    #[serde(default)]
    #[schema(max_length = 256)]
    pub alias: Option<String>,
    /// Refuse their requests from the start (403 `end_user_blocked`).
    #[serde(default)]
    pub blocked: bool,
    #[serde(default)]
    #[schema(schema_with = crate::types::free_json::notes)]
    pub metadata: Option<serde_json::Value>,
    /// Limits to set in the same call. Left out, the gateway's default budget for
    /// end users holds, if there is one.
    #[serde(default)]
    pub limits: Option<LimitsInput>,
}

/// Request body for `PATCH /v1/end-users/{id}`: a field left out stays as it
/// is, `null` clears `alias` or `metadata`, and a `metadata` given replaces the
/// old one whole.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema)]
pub struct UpdateEndUserRequest {
    /// A name to tell them by; `null` takes it off.
    #[serde(default, deserialize_with = "crate::types::patch_field", skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>, max_length = 256)]
    pub alias: Option<Option<String>>,
    /// `true` refuses their requests (403 `end_user_blocked`), `false` lets them through.
    #[serde(default)]
    pub blocked: Option<bool>,
    #[serde(default, deserialize_with = "crate::types::patch_field", skip_serializing_if = "Option::is_none")]
    #[schema(schema_with = crate::types::free_json::notes)]
    pub metadata: Option<Option<serde_json::Value>>,
}

/// Response for `GET /v1/end-users`: a page, newest first.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct EndUserListResponse {
    pub data: Vec<EndUserView>,
    /// End users on every page together.
    pub total: u64,
    pub page: u32,
    pub per_page: u32,
    pub total_pages: u32,
}

// ─── Spend ───────────────────────────────────────────────────────────────────

/// Dimension a spend report is grouped by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SpendGroupBy {
    Hour,
    Day,
    Model,
    Provider,
    MediaType,
    Status,
    Org,
    App,
    Key,
    User,
    EndUser,
    Tag,
}

impl SpendGroupBy {
    pub fn parse(s: &str) -> Option<Self> {
        serde_json::from_value(serde_json::Value::String(s.to_string())).ok()
    }
}

/// Filters shared by the spend report and spend log queries.
#[derive(Debug, Clone, Default)]
pub struct SpendFilter {
    /// One request, by its id.
    pub id: Option<String>,
    /// None only for a platform-admin query across every org.
    pub org_id: Option<String>,
    pub app_id: Option<String>,
    pub from: Option<DateTime<Utc>>,
    pub to: Option<DateTime<Utc>>,
    pub key_id: Option<String>,
    pub user_id: Option<String>,
    pub end_user: Option<String>,
    pub model: Option<String>,
    pub provider: Option<String>,
    pub tag: Option<String>,
    pub status: Option<String>,
}

/// One group of a spend report.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema, PartialEq)]
pub struct SpendReportRow {
    /// The group value: an hour's start (`2026-10-01T14:00:00Z`) or a day
    /// (`2026-10-01`), both in UTC, a model id, a key id, and so on. Null for
    /// the requests that have none: by `key`, those made signed in or with the
    /// master key; by `user`, those of the master key and of keys that belong to
    /// their organization; by `end_user`, those that named none.
    pub group: Option<String>,
    /// What the group is called, where `group` is an id: a key's, an
    /// application's or an organization's name, a person's e-mail address, or an
    /// end user's alias. Null when it has none or is gone, when the caller may
    /// not read it, and where `group` says it all.
    #[serde(default)]
    #[schema(required = true)]
    pub name: Option<String>,
    /// Whose it is, in a report over every organization by `app`, `key`, `user`
    /// or `end_user`: the organization's id. Two organizations may have an end
    /// user of the same id, and then each has a row. Absent in any other report.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub org_id: Option<String>,
    /// That organization's name. Absent once it is gone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub org_name: Option<String>,
    /// Whether these are the requests of applications that have been deleted, in
    /// a report by what nobody knows of those any more: `hour`, `app`, `key`,
    /// `user`, `end_user` or `tag`. `group` is null then. What such requests add
    /// up to stays, by day, model, provider, medium and status, and a report by
    /// one of those has them in its rows. Absent on every other row.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub deleted: bool,
    pub requests: u64,
    pub failed_requests: u64,
    pub cost_usd: f64,
}

/// Response for `GET /v1/spend/report`.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SpendReportResponse {
    pub group_by: SpendGroupBy,
    pub from: Option<DateTime<Utc>>,
    pub to: Option<DateTime<Utc>>,
    /// Every request the report covers, whether or not its group is in `data`.
    pub total_requests: u64,
    /// What those requests cost together.
    pub total_cost_usd: f64,
    /// Whether there are more than the 1,000 groups `data` can hold. It then
    /// has the latest 1,000 hours or days, or the 1,000 groups that cost most.
    pub truncated: bool,
    pub data: Vec<SpendReportRow>,
}

/// One request in the spend log, with its attribution.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, PartialEq)]
pub struct SpendLogEntry {
    pub id: String,
    pub created_at: DateTime<Utc>,
    pub model: String,
    pub provider: String,
    pub media_type: String,
    pub status: String,
    /// What it was charged.
    pub cost_usd: f64,
    /// How long the caller waited for the result: for a video or a 3D model, until
    /// the job was done.
    pub latency_ms: i64,
    pub org_id: Option<String>,
    /// The organization's name.
    #[serde(default)]
    #[schema(required = true)]
    pub org_name: Option<String>,
    pub app_id: Option<String>,
    /// The application's name. Null when the caller may not read it.
    #[serde(default)]
    #[schema(required = true)]
    pub app_name: Option<String>,
    /// The API key it was made with. Null when it was made signed in, or with the
    /// master key.
    pub key_id: Option<String>,
    /// The key's name. Null when there is no such key any more, or when the
    /// caller may not read it (`GET /v1/keys`).
    #[serde(default)]
    #[schema(required = true)]
    pub key_name: Option<String>,
    /// The person who made it: signed in, or whose key it was.
    pub user_id: Option<String>,
    /// The person's e-mail address. Null when they are no member any more, or
    /// when the caller may not read the members.
    #[serde(default)]
    #[schema(required = true)]
    pub user_email: Option<String>,
    /// The end user it was for (`X-Litegen-End-User`), if it named one.
    pub end_user: Option<String>,
    /// Its tags (`X-Litegen-Tags`).
    pub tags: Vec<String>,
    /// Why it failed, at most 2 KB of it: `GET /v1/logs/{id}` has it all. Null
    /// for a request that didn't, and for one whose log the caller may not read:
    /// a Member, a Viewer and a key that acts for one read their own.
    #[serde(default)]
    #[schema(required = true)]
    pub error: Option<String>,
    /// Whether this request was answered from the cache (an image's
    /// `X-Litegen-Cache: hit`): the hit has a row of its own, at what it was
    /// charged. False on every other row, older rows included.
    #[serde(default)]
    #[schema(required = true)]
    pub cache_hit: bool,
}

/// Response for `GET /v1/spend/logs`.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SpendLogsResponse {
    pub data: Vec<SpendLogEntry>,
    pub total: u64,
    pub page: u32,
    pub per_page: u32,
    pub total_pages: u32,
}

/// Who a request is attributed to, written onto its request-log row.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Attribution {
    pub key_id: Option<String>,
    pub user_id: Option<String>,
    pub end_user: Option<String>,
    pub tags: Vec<String>,
}

// ─── Runtime models ──────────────────────────────────────────────────────────

/// Where a served model definition comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ModelSource {
    /// `models/*.yaml`, shipped with the gateway. Read-only through the API.
    Catalog,
    /// Created through `POST /v1/admin/models`.
    Runtime,
}

/// Admin view of one model: its full schema plus management state.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct AdminModelView {
    pub id: String,
    pub source: ModelSource,
    /// Disabled models are hidden from `/v1/models` and refused at generation.
    pub disabled: bool,
    #[serde(serialize_with = "the_row_itself")]
    #[schema(value_type = crate::capabilities::schema::ModelSchema)]
    pub schema: std::sync::Arc<crate::capabilities::schema::ModelSchema>,
}

fn the_row_itself<S: serde::Serializer>(row: &std::sync::Arc<crate::capabilities::schema::ModelSchema>, to: S) -> Result<S::Ok, S::Error> {
    row.as_ref().serialize(to)
}

/// Response for `GET /v1/admin/models`.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct AdminModelListResponse {
    pub data: Vec<AdminModelView>,
}

/// Request body for `PATCH /v1/admin/models/{id}`.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PatchModelStateRequest {
    /// `true` takes the model off the list and refuses it, `false` brings it back.
    pub disabled: bool,
}

/// A runtime model as stored.
#[derive(Debug, Clone)]
pub struct StoredRuntimeModel {
    pub id: String,
    pub schema_json: String,
    pub updated_by: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

// ─── Provider configs ────────────────────────────────────────────────────────

/// Secret part of a runtime provider config. Encrypted at rest; never returned.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema, PartialEq)]
pub struct ProviderSecrets {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
    /// Weighted key pool, `"key:weight,key:weight"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_keys: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_secret: Option<String>,
}

impl ProviderSecrets {
    pub fn is_empty(&self) -> bool {
        self.api_key.is_none() && self.api_keys.is_none() && self.key_id.is_none() && self.key_secret.is_none()
    }

    /// Fill each unset field from `other`.
    pub fn or(self, other: &ProviderSecrets) -> ProviderSecrets {
        ProviderSecrets {
            api_key: self.api_key.or_else(|| other.api_key.clone()),
            api_keys: self.api_keys.or_else(|| other.api_keys.clone()),
            key_id: self.key_id.or_else(|| other.key_id.clone()),
            key_secret: self.key_secret.or_else(|| other.key_secret.clone()),
        }
    }
}

/// The part of a runtime provider config that isn't a key. Unset fields fall
/// back to the provider's env/YAML config. `extra_headers` values may carry a
/// gateway's own auth: they are never shown back, and the audit log keeps
/// only their names.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema, PartialEq)]
pub struct ProviderSettings {
    /// Where the vendor's API is reached, when that isn't its own address: a
    /// proxy, as an http(s) URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(max_length = 2048)]
    pub api_base: Option<String>,
    /// The vendor's own name for a model, by the model's id, where it isn't the
    /// part of the id after `<provider>/`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(max_length = 256)]
    pub model_mapping: Option<std::collections::HashMap<String, String>>,
    /// Headers to send with every request to the vendor, by name. Their values
    /// aren't shown back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(max_length = 8192)]
    pub extra_headers: Option<std::collections::HashMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(schema_with = crate::types::free_json::options)]
    pub options: Option<serde_json::Value>,
    /// The region its requests are signed for, such as `us-west-2` (Bedrock, Tencent).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(max_length = 256)]
    pub region: Option<String>,
    /// What the vendor needs to know beside the key, by name: Alibaba's
    /// `workspace_id`. It is shown back, so never a secret.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(max_length = 2048)]
    pub credentials_extra: Option<std::collections::HashMap<String, String>>,
    /// False takes the provider out of service until re-enabled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
}

/// Request body for `POST /v1/admin/providers/import-keys`.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ImportProviderKeysRequest {
    /// The file to read, on the server's own disk: one the operator listed in
    /// `provider_key_files`, or one in a directory listed there. Leave it out
    /// when only one file is listed.
    #[serde(default)]
    #[schema(max_length = 4096)]
    pub file: Option<String>,
    /// Import only these providers' keys. Default: every provider the file has
    /// a key for.
    #[serde(default)]
    #[schema(max_length = 256)]
    pub providers: Option<Vec<String>>,
    /// Whose key a variable of the file holds, when its name doesn't say:
    /// `{"MY_IMAGE_KEY": "fal"}`, or `"bedrock.key_id"` and
    /// `"bedrock.key_secret"` for a key pair.
    #[serde(default)]
    #[schema(max_length = 256)]
    pub variables: std::collections::HashMap<String, String>,
    /// Replace a different key that is already stored. Default: keep it.
    #[serde(default)]
    pub overwrite: bool,
    /// Say what an import would do, and store nothing.
    #[serde(default)]
    pub dry_run: bool,
    /// Show each key to its vendor first, on a dry run too, with a request
    /// that costs nothing, and don't store one the vendor refuses. A vendor
    /// that can't be asked stops nothing. Default: true.
    #[serde(default = "ask_the_vendor")]
    pub check: bool,
}

fn ask_the_vendor() -> bool {
    true
}

/// What an import did, or on a dry run would do, with one provider's key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKeyImportStatus {
    /// Stored: the provider had no stored key.
    Imported,
    /// Stored over another key (`overwrite`).
    Replaced,
    /// Already the stored key.
    Unchanged,
    /// Another key is stored, and `overwrite` is false.
    Kept,
    /// Not stored: the file's part of the credential isn't enough, or what it
    /// sets beside the key can't work; `detail` says which.
    Incomplete,
    /// Not stored: the vendor doesn't take this key, and `vendor` says how it
    /// put that. `check: false` stores it anyway.
    Refused,
}

/// What a vendor said about a key, asked with a request that costs nothing.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct VendorKeyCheck {
    pub verdict: crate::providers::key_check::KeyVerdict,
    /// The vendor takes the key, and its account can't pay: nothing is made on
    /// it until somebody tops it up.
    #[serde(default)]
    #[schema(required = true)]
    pub no_credit: bool,
    /// One sentence, with the vendor's own words where it gave any. Never a
    /// key.
    pub message: String,
}

impl From<crate::providers::key_check::KeyCheck> for VendorKeyCheck {
    fn from(check: crate::providers::key_check::KeyCheck) -> Self {
        Self { verdict: check.verdict, no_credit: check.no_credit, message: check.message }
    }
}

/// Response for a question about a stored key: `POST
/// /v1/orgs/{org_id}/provider-credentials/{provider}/check` and `POST
/// /v1/admin/providers/{name}/check`.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct StoredKeyCheck {
    /// The vendor's word on the key; on a pool of them, on the worst.
    pub vendor: VendorKeyCheck,
}

/// One provider's outcome in an import. Never its key.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ImportedProviderKey {
    pub provider: String,
    pub status: ProviderKeyImportStatus,
    /// The file's variables it was read from.
    pub variables: Vec<String>,
    /// Last 4 characters of the file's key, e.g. `…a1b2`.
    pub key_hint: Option<String>,
    pub detail: Option<String>,
    /// What the vendor said about the file's key; absent when it wasn't asked
    /// (`check: false`, or an incomplete credential).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vendor: Option<VendorKeyCheck>,
}

/// Response for `POST /v1/admin/providers/import-keys`. It holds no key.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ImportProviderKeysResponse {
    /// The file read, symlinks resolved.
    pub file: String,
    pub dry_run: bool,
    /// Each provider the file has a key for, by name.
    pub data: Vec<ImportedProviderKey>,
    /// Variables whose name mentions a provider without being one litegen
    /// knows. Say whose they are in `variables` to import them.
    pub unmatched: Vec<String>,
    /// How many other variables the file has; their names aren't shown.
    pub other_variables: u32,
    /// Lines that couldn't be read as a variable.
    pub unreadable_lines: u32,
    pub warnings: Vec<String>,
}

/// Request body for `PUT /v1/admin/providers/{name}`. Secret fields left out
/// keep their stored (or env) value, so an api_base change needs no key.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema)]
pub struct PutProviderConfigRequest {
    /// The vendor's API key. It is stored encrypted and never shown back.
    #[serde(default)]
    #[schema(max_length = 16384)]
    pub api_key: Option<String>,
    /// Several keys that share the requests by weight, in the place of
    /// `api_key`: `key:weight,key:weight`.
    #[serde(default)]
    #[schema(max_length = 65536)]
    pub api_keys: Option<String>,
    /// The id of a key pair, for a vendor that has them (Bedrock, Tencent).
    #[serde(default)]
    #[schema(max_length = 16384)]
    pub key_id: Option<String>,
    /// The secret of a key pair. It is stored encrypted and never shown back.
    #[serde(default)]
    #[schema(max_length = 16384)]
    pub key_secret: Option<String>,
    /// Headers that keep the value they have, by name: a GET answers with the
    /// names alone, so what it answered can be sent back. A header that is
    /// named neither here nor in `extra_headers` goes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(max_length = 8192)]
    pub extra_header_names: Option<Vec<String>>,
    #[serde(default, flatten)]
    pub settings: ProviderSettings,
}

/// Request body for `PATCH /v1/admin/providers/{name}`: a field sent is set,
/// `null` clears it, a field left out keeps its stored value. A key
/// (`api_key`, `api_keys`, `key_id`, `key_secret`) left out or `null` keeps
/// its stored value, and one sent as `""` removes it, so the env/YAML key
/// applies again.
#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
pub struct PatchProviderConfigRequest {
    /// The vendor's API key. It is stored encrypted and never shown back.
    #[serde(default)]
    #[schema(max_length = 16384)]
    pub api_key: Option<String>,
    /// Several keys that share the requests by weight, in the place of
    /// `api_key`: `key:weight,key:weight`.
    #[serde(default)]
    #[schema(max_length = 65536)]
    pub api_keys: Option<String>,
    /// The id of a key pair, for a vendor that has them (Bedrock, Tencent).
    #[serde(default)]
    #[schema(max_length = 16384)]
    pub key_id: Option<String>,
    /// The secret of a key pair. It is stored encrypted and never shown back.
    #[serde(default)]
    #[schema(max_length = 16384)]
    pub key_secret: Option<String>,
    /// Where the vendor's API is reached, when that isn't its own address: a
    /// proxy, as an http(s) URL.
    #[serde(default, deserialize_with = "crate::types::patch_field")]
    #[schema(value_type = Option<String>, max_length = 2048)]
    pub api_base: Option<Option<String>>,
    /// The vendor's own name for a model, by the model's id, where it isn't the
    /// part of the id after `<provider>/`.
    #[serde(default, deserialize_with = "crate::types::patch_field")]
    #[schema(value_type = Option<std::collections::HashMap<String, String>>, max_length = 256)]
    pub model_mapping: Option<Option<std::collections::HashMap<String, String>>>,
    /// Headers to send with every request to the vendor, by name. Their values
    /// aren't shown back.
    #[serde(default, deserialize_with = "crate::types::patch_field")]
    #[schema(value_type = Option<std::collections::HashMap<String, String>>, max_length = 8192)]
    pub extra_headers: Option<Option<std::collections::HashMap<String, String>>>,
    #[serde(default, deserialize_with = "crate::types::patch_field")]
    #[schema(schema_with = crate::types::free_json::options)]
    pub options: Option<Option<serde_json::Value>>,
    /// The region its requests are signed for, such as `us-west-2` (Bedrock, Tencent).
    #[serde(default, deserialize_with = "crate::types::patch_field")]
    #[schema(value_type = Option<String>, max_length = 256)]
    pub region: Option<Option<String>>,
    /// What the vendor needs to know beside the key, by name: Alibaba's
    /// `workspace_id`. It is shown back, so never a secret.
    #[serde(default, deserialize_with = "crate::types::patch_field")]
    #[schema(value_type = Option<std::collections::HashMap<String, String>>, max_length = 2048)]
    pub credentials_extra: Option<Option<std::collections::HashMap<String, String>>>,
    /// False takes the provider out of service until re-enabled.
    #[serde(default, deserialize_with = "crate::types::patch_field")]
    #[schema(value_type = Option<bool>)]
    pub enabled: Option<Option<bool>>,
}

impl PatchProviderConfigRequest {
    /// The settings it sends with a value, as a PUT body holds them.
    pub fn sent_settings(&self) -> ProviderSettings {
        ProviderSettings {
            api_base: self.api_base.clone().flatten(),
            model_mapping: self.model_mapping.clone().flatten(),
            extra_headers: self.extra_headers.clone().flatten(),
            options: self.options.clone().flatten(),
            region: self.region.clone().flatten(),
            credentials_extra: self.credentials_extra.clone().flatten(),
            enabled: self.enabled.flatten(),
        }
    }

    /// `stored` with this PATCH applied: for each field it sends, the value in
    /// `sent` (its [`Self::sent_settings`] as the save reads them; `None` for
    /// a field sent as `null`), and the stored one for each it leaves out.
    pub fn applied_to(&self, stored: ProviderSettings, sent: ProviderSettings) -> ProviderSettings {
        fn pick<T, U>(field: &Option<U>, sent: Option<T>, stored: Option<T>) -> Option<T> {
            if field.is_some() {
                sent
            } else {
                stored
            }
        }
        ProviderSettings {
            api_base: pick(&self.api_base, sent.api_base, stored.api_base),
            model_mapping: pick(&self.model_mapping, sent.model_mapping, stored.model_mapping),
            extra_headers: pick(&self.extra_headers, sent.extra_headers, stored.extra_headers),
            options: pick(&self.options, sent.options, stored.options),
            region: pick(&self.region, sent.region, stored.region),
            credentials_extra: pick(&self.credentials_extra, sent.credentials_extra, stored.credentials_extra),
            enabled: pick(&self.enabled, sent.enabled, stored.enabled),
        }
    }
}

/// A runtime provider config as stored.
#[derive(Debug, Clone)]
pub struct StoredProviderConfig {
    pub provider: String,
    pub ciphertext: Option<String>,
    pub nonce: Option<String>,
    pub display_hint: Option<String>,
    pub settings_json: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Admin view of one provider: what is configured, with every secret masked.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ProviderConfigView {
    pub name: String,
    /// Media this adapter can serve: image, video, model3d.
    pub modalities: Vec<String>,
    /// Whether a live instance is registered and serving requests.
    pub active: bool,
    /// Where the effective config comes from: `env`, `runtime` or `none`.
    pub source: String,
    /// Last 4 characters of the effective key, e.g. `…a1b2`. Never the secret.
    pub key_hint: Option<String>,
    /// Whether it has a key, or whatever else signs its requests.
    pub has_secret: bool,
    /// The api_base in force, with `[redacted]` for its user info
    /// (`https://[redacted]@host/v1`). Sent back unchanged in a PUT or PATCH,
    /// it keeps the URL in force.
    pub api_base: Option<String>,
    pub region: Option<String>,
    /// What the vendor is told beside the key, such as Alibaba's `workspace_id`.
    pub credentials_extra: std::collections::HashMap<String, String>,
    /// The vendor's own name for a model, by the model's id, where it isn't the
    /// part of the id after `<provider>/`.
    pub model_mapping: std::collections::HashMap<String, String>,
    /// Header names only; values can carry secrets.
    pub extra_header_names: Vec<String>,
    /// The options in force, with `[redacted]` for the user info of each URL
    /// in them, as for `api_base`. Sent back unchanged in a PUT or PATCH, such
    /// a URL keeps the one in force.
    pub options: Option<serde_json::Value>,
    pub enabled: bool,
    pub updated_at: Option<DateTime<Utc>>,
}

/// Response for `GET /v1/admin/providers`.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ProviderConfigListResponse {
    pub data: Vec<ProviderConfigView>,
}

// ─── Routing + gateway settings ──────────────────────────────────────────────

/// One provider a route can send a request to.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, PartialEq)]
pub struct RouteDeployment {
    #[schema(max_length = 256)]
    pub provider: String,
    /// The model it runs, one of this provider's (`fal/gpt-image-2.6-flare` for
    /// a route of `openai/gpt-image-2.6-flare`): a request is held to that
    /// model's params and costs its price. Left out, it runs the model that was asked for when
    /// that is its own or in its `model_mapping`, else its model of the same
    /// name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(max_length = 256)]
    pub model: Option<String>,
    /// Its share of the requests under `weighted_round_robin`, 1 to 10000.
    #[serde(default = "default_weight")]
    pub weight: u32,
    /// How many times it is asked again after a failure that may pass, 0 to 100.
    #[serde(default = "default_retries")]
    pub max_retries: u32,
    /// How long it has to answer, 1 to 86400 seconds.
    #[serde(default = "default_timeout")]
    pub timeout_seconds: u64,
    /// Requests a minute it is sent, retries included, over every replica that
    /// shares a Redis. Past it the next deployment serves. 0 is no limit.
    #[serde(default)]
    pub rpm_limit: u32,
}

fn default_weight() -> u32 {
    1
}
fn default_retries() -> u32 {
    2
}
fn default_timeout() -> u64 {
    120
}

/// A model route: which providers serve models matching `model`, and how.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, PartialEq)]
pub struct RouteSpec {
    /// Exact model id, `prefix/*` or `*`.
    #[schema(max_length = 256)]
    pub model: String,
    /// The providers, in the order a `fallback` asks them.
    pub deployments: Vec<RouteDeployment>,
    /// `fallback` (default), `weighted_round_robin`, `lowest_cost` or `lowest_latency`.
    #[serde(default)]
    #[schema(max_length = 256)]
    pub strategy: Option<String>,
    /// Whether answers for its models are cached. Left out, as the gateway's settings say.
    #[serde(default)]
    pub cache_enabled: Option<bool>,
    /// How long those are kept. Left out, as the gateway's settings say.
    #[serde(default)]
    pub cache_ttl_seconds: Option<u64>,
}

/// Body and response for `GET`/`PUT /v1/admin/routes`.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct RoutesDocument {
    /// `config` while the routes come from litegen.yaml, `runtime` once replaced through the API.
    #[serde(default)]
    #[schema(max_length = 256)]
    pub source: Option<String>,
    /// Every route, in order: a model is served by the first whose pattern has it.
    pub routes: Vec<RouteSpec>,
}

/// Gateway-wide settings editable at runtime.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema, PartialEq)]
pub struct GatewaySettings {
    /// Percent added on top of provider cost when billing. Overrides the config
    /// value. Whoever lists the models reads it there, beside each one's price.
    pub cost_markup_percent: Option<f64>,
    /// URL that is told of what needs the gateway's operator: a budget that is
    /// reached, a vendor that refuses the gateway's key or keeps failing, a
    /// webhook that no receiver takes, a store that takes no files. A Slack or a
    /// Discord webhook's URL works as it is.
    #[schema(max_length = 2048)]
    pub alert_webhook_url: Option<String>,
    /// Default hard budget (USD) for an end user with no limits of its own. A
    /// change holds at once for every end user that follows it. Unlike most
    /// fields, a PUT that leaves it out keeps it. `null` takes it off, and the
    /// one in `litegen.yaml` holds, if that has one.
    #[serde(default, deserialize_with = "crate::types::patch_field")]
    #[schema(value_type = Option<f64>)]
    pub default_end_user_max_budget_usd: Option<Option<f64>>,
    /// Window for that default end-user budget, such as `30d`. `null`: it never
    /// resets. A PUT that leaves it out keeps it. It goes with an amount: a new
    /// one is refused while none is sent or stored.
    #[serde(default, deserialize_with = "crate::types::patch_field")]
    #[schema(value_type = Option<String>, max_length = 256)]
    pub default_end_user_budget_duration: Option<Option<String>>,
    /// Default hard budget (USD) for what an organization may use on the
    /// gateway's own vendor keys, while the operator set no limits for it
    /// (`/v1/admin/orgs/{id}/limits`). 0 leaves an organization only the models
    /// it has vendor keys of its own for. Not for the organization a
    /// single-tenant deployment runs on. A change holds at once for every
    /// organization that follows it. Unlike most fields, a PUT that leaves it
    /// out keeps it. `null` takes it off, and the one in `litegen.yaml` holds,
    /// if that has one.
    #[serde(default, deserialize_with = "crate::types::patch_field")]
    #[schema(value_type = Option<f64>)]
    pub default_org_max_budget_usd: Option<Option<f64>>,
    /// Window for that default organization budget, such as `30d`. `null`: it
    /// never resets. A PUT that leaves it out keeps it. It goes with an amount: a
    /// new one is refused while none is sent or stored.
    #[serde(default, deserialize_with = "crate::types::patch_field")]
    #[schema(value_type = Option<String>, max_length = 256)]
    pub default_org_budget_duration: Option<Option<String>>,
    /// How stored outputs are handed out, unless an app says otherwise.
    /// Overrides `storage_access.mode` in the config.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storage_access_mode: Option<crate::access::AccessMode>,
    /// Which keys may open a stored output. Overrides `storage_access.owner_scope`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storage_access_owner_scope: Option<crate::access::OwnerScope>,
    /// How long a signed link works, 60 to 604800 seconds. Overrides
    /// `storage_access.signed_url_ttl_seconds`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storage_access_signed_url_ttl_seconds: Option<u32>,
    /// Whether litegen keeps a copy of each output. Overrides `storage_access.keep_outputs`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storage_access_keep_outputs: Option<bool>,
    /// Days after which kept files are deleted, 0 to 36500 (0: until deleted).
    /// Overrides `storage_access.retention_days`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storage_access_retention_days: Option<u32>,
    /// Who signs a signed link: `store` or `litegen`. Overrides `storage_access.signed_links`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storage_access_signed_links: Option<crate::access::SignedLinks>,
    /// Whether image answers are cached. Overrides `cache.enabled`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_enabled: Option<bool>,
    /// How long a cached answer lives, 1 to 604800 s. Overrides `cache.default_ttl_seconds`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_ttl_seconds: Option<u64>,
    /// How many answers the cache holds, 1 to 1000000. Overrides `cache.max_items`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_max_items: Option<u64>,
    /// About how much memory the cached answers may take on each replica, in
    /// bytes, 1048576 to 68719476736. Overrides `cache.max_bytes`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_max_bytes: Option<u64>,
    /// Whether a cache hit is charged the cached answer's price (default
    /// true). False makes hits free, as LiteLLM does; either way the hit's log
    /// row says `cache_hit`. Overrides `cache.charge_hits`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_charge_hits: Option<bool>,
    /// Tries after the first for a retryable vendor error, 0 to 5. Overrides `retries.max_retries`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_max_retries: Option<u32>,
    /// The longest first wait before a retry, 0 to 60000 ms. Overrides `retries.backoff_ms`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_backoff_ms: Option<u64>,
    /// The longest any wait may be, up to 60000 ms. Overrides `retries.max_backoff_ms`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_max_backoff_ms: Option<u64>,
    /// Seconds one vendor call may take, 5 to 3600. Overrides `server.vendor_timeout_secs`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vendor_timeout_seconds: Option<u64>,
    /// Failures in a row of one model that open its breaker, 1 to 1000. Overrides `circuit_breaker.threshold`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub circuit_breaker_threshold: Option<u32>,
    /// Seconds an open breaker stays open, 1 to 3600. Overrides `circuit_breaker.open_for_seconds`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub circuit_breaker_open_for_seconds: Option<u64>,
    /// Encrypt the credentials inside runtime provider configs at rest (the
    /// keys are always encrypted): each `extra_headers` value, and the user
    /// info of `api_base` and of the URLs in `options`, are stored with the
    /// config's encrypted keys, and the row keeps `[redacted]` in their place.
    /// Needs `LITEGEN__SECRETS_KEY`. Off (the default), they are stored in
    /// plain text, as versions before 2026-11-15 read them. Unlike most
    /// fields, a PUT that leaves it out keeps its stored value; `null` or
    /// `false` turns it off. Each save of these settings stores every runtime
    /// provider config again as this says. Turn it on once every replica runs
    /// this version, and off before a rollback.
    #[serde(default, deserialize_with = "crate::types::patch_field", skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<bool>)]
    pub encrypt_provider_credentials: Option<Option<bool>>,
}

impl GatewaySettings {
    /// The default budget these settings give a principal of kind `t`, if any.
    pub fn default_budget(&self, t: EntityType) -> Option<DefaultBudget> {
        let (max_usd, duration) = match t {
            EntityType::EndUser => (self.default_end_user_max_budget_usd??, &self.default_end_user_budget_duration),
            EntityType::OrgCap => (self.default_org_max_budget_usd??, &self.default_org_budget_duration),
            EntityType::Key | EntityType::Org | EntityType::App | EntityType::Member => return None,
        };
        Some(DefaultBudget { max_usd, duration: duration.clone().flatten() })
    }
}

/// A default budget in force (`GET /v1/admin/settings`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct EffectiveBudget {
    pub max_budget_usd: f64,
    /// Its window, such as `30d`. Null: it never resets.
    pub budget_duration: Option<String>,
}

impl From<DefaultBudget> for EffectiveBudget {
    fn from(b: DefaultBudget) -> Self {
        Self { max_budget_usd: b.max_usd, budget_duration: b.duration }
    }
}

/// The cache in force (`GET /v1/admin/settings`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct EffectiveCache {
    /// Whether image answers are cached.
    pub enabled: bool,
    /// How long a cached answer lives.
    pub ttl_seconds: u64,
    /// How many answers the cache holds.
    pub max_items: u64,
    /// About how many bytes each replica's cache may hold.
    pub max_bytes: u64,
    /// Whether a cache hit is charged the cached answer's price (default
    /// true). False makes hits free, as LiteLLM does; either way the hit's log
    /// row says `cache_hit`.
    pub charge_hits: bool,
}

/// Retries in force (`GET /v1/admin/settings`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct EffectiveRetries {
    /// Tries after the first for a retryable vendor error.
    pub max_retries: u32,
    /// The longest first wait before a retry.
    pub backoff_ms: u64,
    /// The longest any wait may be.
    pub max_backoff_ms: u64,
}

/// The circuit breaker in force (`GET /v1/admin/settings`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct EffectiveBreaker {
    /// Failures in a row of one model that open its breaker.
    pub threshold: u32,
    /// How long an open breaker stays open.
    pub open_for_seconds: u64,
}

/// The lowest and the highest value a setting takes, both allowed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SettingRange {
    pub min: u64,
    pub max: u64,
}

impl SettingRange {
    const fn new(min: u64, max: u64) -> Self {
        SettingRange { min, max }
    }

    /// Whether `v` lies in the range.
    pub fn holds(self, v: u64) -> bool {
        (self.min..=self.max).contains(&v)
    }
}

/// The range of each numeric gateway setting, named as the setting is: what
/// `PUT /v1/admin/settings` holds it to, served so a client need not keep a
/// copy. The default budgets have no upper bound, so they have none.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct GatewaySettingLimits {
    pub cost_markup_percent: SettingRange,
    pub cache_ttl_seconds: SettingRange,
    pub cache_max_items: SettingRange,
    pub cache_max_bytes: SettingRange,
    pub retry_max_retries: SettingRange,
    pub retry_backoff_ms: SettingRange,
    pub retry_max_backoff_ms: SettingRange,
    pub vendor_timeout_seconds: SettingRange,
    pub circuit_breaker_threshold: SettingRange,
    pub circuit_breaker_open_for_seconds: SettingRange,
    pub storage_access_signed_url_ttl_seconds: SettingRange,
    pub storage_access_retention_days: SettingRange,
}

impl GatewaySettingLimits {
    /// The ranges `management::runtime::validate_gateway_settings` checks.
    pub const ALLOWED: Self = GatewaySettingLimits {
        cost_markup_percent: SettingRange::new(0, 1000),
        cache_ttl_seconds: SettingRange::new(1, 604_800),
        cache_max_items: SettingRange::new(1, 1_000_000),
        cache_max_bytes: SettingRange::new(1_048_576, 68_719_476_736),
        retry_max_retries: SettingRange::new(0, 5),
        retry_backoff_ms: SettingRange::new(0, 60_000),
        retry_max_backoff_ms: SettingRange::new(0, 60_000),
        vendor_timeout_seconds: SettingRange::new(5, 3600),
        circuit_breaker_threshold: SettingRange::new(1, 1000),
        circuit_breaker_open_for_seconds: SettingRange::new(1, 3600),
        storage_access_signed_url_ttl_seconds: SettingRange::new(
            crate::access::MIN_SIGNED_URL_TTL_SECONDS as u64,
            crate::access::MAX_SIGNED_URL_TTL_SECONDS as u64,
        ),
        storage_access_retention_days: SettingRange::new(0, crate::access::MAX_RETENTION_DAYS as u64),
    };
}

/// Response for `GET /v1/admin/settings`: the stored overrides plus the
/// values in effect.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct GatewaySettingsView {
    /// What was set here. The rest is as `litegen.yaml` says.
    pub settings: GatewaySettings,
    /// The markup in force, on top of the vendor's price.
    pub effective_cost_markup_percent: f64,
    /// Who may open stored outputs for an app with no settings of its own:
    /// these settings, else `storage_access` in `litegen.yaml`.
    pub effective_storage_access: crate::access::AccessSettings,
    /// The cache in force: these settings, else `cache` in `litegen.yaml`.
    pub effective_cache: EffectiveCache,
    /// Answers the cache holds now (on this replica).
    pub cache_entries: u64,
    /// Retries in force: these settings, else `retries` in `litegen.yaml`.
    pub effective_retries: EffectiveRetries,
    /// The vendor call timeout in force, in seconds.
    pub effective_vendor_timeout_seconds: u64,
    /// The circuit breaker in force.
    pub effective_circuit_breaker: EffectiveBreaker,
    /// The budget of an organization the operator set no limits for: these
    /// settings', else `default_org_max_budget_usd` in `litegen.yaml`. Null
    /// when nothing holds one.
    pub effective_default_org_budget: Option<EffectiveBudget>,
    /// The budget of an end user with no limits of its own: these settings',
    /// else `default_end_user_max_budget_usd` in `litegen.yaml`.
    pub effective_default_end_user_budget: Option<EffectiveBudget>,
    /// The range of each numeric setting, both ends allowed, as `PUT
    /// /v1/admin/settings` checks them: a value outside its range is a 400
    /// `invalid_settings`. `retry_max_backoff_ms` must also be at least
    /// `retry_backoff_ms`.
    pub limits: GatewaySettingLimits,
}
