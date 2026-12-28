//! [`ManagementStore`] for the SQLite and Postgres backends.
//!
//! One body, expanded twice by `impl_management_store!`. Static SQL is written
//! with `?` placeholders and passed through `$sql` (identity for SQLite,
//! `?` → `$n` for Postgres); dynamic queries use `QueryBuilder`, which numbers
//! placeholders itself. The only other per-backend pieces are how a day and an
//! hour are read off `request_logs.created_at`, how a timestamp is bound
//! against it (SQLite stores that column as `YYYY-MM-DD HH:MM:SS` text), and
//! what a report by key is grouped by.
//!
//! What a list or a report finds is planned each time for whom it is asked
//! (`persistent(false)`; `db::lists` says why).

use async_trait::async_trait;
use chrono::{DateTime, Datelike, Utc};

use super::budget::{DefaultBudget, HAIR};
use super::reservations_sql::fits;
use super::set_by_others::Asked;
use super::store::{BudgetKind, ManagementStore, MAX_SPEND_GROUPS};
use super::types::*;
use crate::db::listed::{beginning, listed, names, page_rows, texts, Col, Dialect as _, Way, MOST_OF_A_PAGE};
use crate::db::{KeyRefusal, KeyWriter, Listed, PostgresDatabase, SqliteDatabase};
use crate::types::free_json::FreeJson;

texts! {
    LimitsRow: metadata;
    EndUserRow: metadata;
}

#[derive(sqlx::FromRow)]
struct LimitsRow {
    entity_type: String,
    entity_id: String,
    org_id: Option<String>,
    max_budget_usd: Option<f64>,
    soft_budget_usd: Option<f64>,
    budget_duration: Option<String>,
    spend_usd: f64,
    budget_reset_at: Option<DateTime<Utc>>,
    budget_day: Option<i32>,
    soft_budget_alerted_at: Option<DateTime<Utc>>,
    hard_budget_alerted_at: Option<DateTime<Utc>>,
    allowed_models: Option<String>,
    max_parallel_requests: Option<i64>,
    rpm_limit: Option<i64>,
    metadata: Option<String>,
    follows_default: bool,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
    #[sqlx(default)]
    left_out: Option<String>,
}

const LIMITS_COLS: &str = "entity_type, entity_id, org_id, max_budget_usd, soft_budget_usd, budget_duration, \
    spend_usd, budget_reset_at, soft_budget_alerted_at, hard_budget_alerted_at, allowed_models, \
    max_parallel_requests, rpm_limit, metadata, follows_default, budget_day, created_at, updated_at";

/// The same in a list. Its allowlist has room for every model there is three
/// times, and is there however full the page is: without one a row would say that
/// any model may be used, and one that doesn't fit says that none may.
const LISTED_LIMITS: [Col; 6] = [
    Col::As("entity_type, entity_id, org_id, max_budget_usd, soft_budget_usd, spend_usd, budget_reset_at"),
    Col::name("budget_duration"),
    Col::As("soft_budget_alerted_at, hard_budget_alerted_at, max_parallel_requests, rpm_limit"),
    Col::List("allowed_models", 64 * 1024),
    Col::text("metadata"),
    Col::As("follows_default, budget_day, created_at, updated_at"),
];

fn limits_from_row(r: LimitsRow) -> Option<EntityLimits> {
    Some(EntityLimits {
        entity_type: EntityType::parse(&r.entity_type)?,
        entity_id: r.entity_id,
        org_id: r.org_id,
        max_budget_usd: r.max_budget_usd,
        soft_budget_usd: r.soft_budget_usd,
        budget_duration: r.budget_duration,
        spend_usd: r.spend_usd,
        budget_reset_at: r.budget_reset_at,
        budget_day: r.budget_day.and_then(|v| u32::try_from(v).ok()),
        soft_budget_alerted_at: r.soft_budget_alerted_at,
        hard_budget_alerted_at: r.hard_budget_alerted_at,
        allowed_models: r.allowed_models.as_deref().and_then(|s| serde_json::from_str(s).ok()),
        max_parallel_requests: r.max_parallel_requests.and_then(|v| u32::try_from(v).ok()),
        rpm_limit: r.rpm_limit.and_then(|v| u32::try_from(v).ok()),
        metadata: r.metadata.and_then(FreeJson::stored),
        follows_default: r.follows_default,
        created_at: r.created_at,
        updated_at: r.updated_at,
        entity_name: None,
        left_out: names(r.left_out),
    })
}

#[derive(sqlx::FromRow)]
struct EndUserRow {
    org_id: String,
    end_user_id: String,
    alias: Option<String>,
    blocked: bool,
    metadata: Option<String>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
    last_seen_at: Option<DateTime<Utc>>,
    #[sqlx(default)]
    left_out: Option<String>,
}

const END_USER_COLS: &str = "org_id, end_user_id, alias, blocked, metadata, created_at, updated_at, last_seen_at";

/// The same in a list.
const LISTED_END_USER: [Col; 4] =
    [Col::As("org_id, end_user_id, blocked"), Col::name("alias"), Col::text("metadata"), Col::As("created_at, updated_at, last_seen_at")];

fn end_user_from_row(r: EndUserRow) -> EndUser {
    EndUser {
        id: r.end_user_id,
        org_id: r.org_id,
        alias: r.alias,
        blocked: r.blocked,
        metadata: r.metadata.and_then(FreeJson::stored),
        created_at: r.created_at,
        updated_at: r.updated_at,
        last_seen_at: r.last_seen_at,
        left_out: names(r.left_out),
    }
}

#[derive(sqlx::FromRow)]
struct SpendRow {
    grp: Option<String>,
    /// Whose it is, in a report over every organization.
    org: Option<String>,
    /// Whether it is what deleted applications came to, by something that isn't
    /// known of them any more.
    deleted: bool,
    requests: i64,
    failed: i64,
    cost: f64,
}

#[derive(sqlx::FromRow)]
struct SpendLogRow {
    id: String,
    created_at: DateTime<Utc>,
    model: String,
    provider: String,
    media_type: String,
    status: String,
    cost_usd: f64,
    latency_ms: i64,
    org_id: Option<String>,
    app_id: Option<String>,
    key_id: Option<String>,
    user_id: Option<String>,
    end_user: Option<String>,
    cache_hit: bool,
    error: Option<String>,
}

/// The most bytes that a row of the spend log has of why its request failed.
pub(crate) const MOST_OF_AN_ERROR: usize = 2048;

#[derive(sqlx::FromRow)]
struct RuntimeModelRow {
    id: String,
    schema_json: String,
    updated_by: Option<String>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

#[derive(sqlx::FromRow)]
struct ProviderConfigRow {
    provider: String,
    ciphertext: Option<String>,
    nonce: Option<String>,
    display_hint: Option<String>,
    settings_json: String,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

const PROVIDER_CONFIG_COLS: &str = "provider, ciphertext, nonce, display_hint, settings_json, created_at, updated_at";

fn provider_config_from_row(r: ProviderConfigRow) -> StoredProviderConfig {
    StoredProviderConfig {
        provider: r.provider,
        ciphertext: r.ciphertext,
        nonce: r.nonce,
        display_hint: r.display_hint,
        settings_json: r.settings_json,
        created_at: r.created_at,
        updated_at: r.updated_at,
    }
}

/// The column of the sums of deleted applications (`db::sums`) that a spend report
/// groups by, if they have it.
fn sum_column(g: SpendGroupBy) -> Option<&'static str> {
    match g {
        SpendGroupBy::Day => Some("s.day"),
        SpendGroupBy::Model => Some("s.model"),
        SpendGroupBy::Provider => Some("s.provider"),
        SpendGroupBy::MediaType => Some("s.media_type"),
        SpendGroupBy::Status => Some("s.status"),
        SpendGroupBy::Org => Some("s.org_id"),
        SpendGroupBy::Hour | SpendGroupBy::App | SpendGroupBy::Key | SpendGroupBy::User | SpendGroupBy::EndUser | SpendGroupBy::Tag => None,
    }
}

/// Whether the sums of deleted applications count for what `f` asks: they don't
/// say which requests they are of, nor whose.
fn sums_count(f: &SpendFilter) -> bool {
    [&f.id, &f.app_id, &f.key_id, &f.user_id, &f.end_user, &f.tag].into_iter().all(Option::is_none)
}

/// The request-log column a spend report groups by (tag is a join, handled apart,
/// and a key is each database's own to say).
fn group_column(g: SpendGroupBy) -> &'static str {
    match g {
        SpendGroupBy::Model => "rl.model",
        SpendGroupBy::Provider => "rl.provider",
        SpendGroupBy::MediaType => "rl.media_type",
        SpendGroupBy::Status => "rl.status",
        SpendGroupBy::Org => "rl.org_id",
        SpendGroupBy::App => "rl.app_id",
        SpendGroupBy::User => "rl.user_id",
        SpendGroupBy::EndUser => "rl.end_user",
        SpendGroupBy::Hour | SpendGroupBy::Day | SpendGroupBy::Key | SpendGroupBy::Tag => unreachable!("handled by the caller"),
    }
}

pub(crate) fn identity_sql(s: &str) -> String {
    s.to_string()
}

/// Rewrite `?` placeholders as Postgres `$1, $2, …`.
pub(crate) fn pg_sql(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    let mut n = 0;
    for c in s.chars() {
        if c == '?' {
            n += 1;
            out.push('$');
            out.push_str(&n.to_string());
        } else {
            out.push(c);
        }
    }
    out
}

fn sqlite_ts(dt: DateTime<Utc>) -> String {
    dt.format("%Y-%m-%d %H:%M:%S").to_string()
}

fn pg_ts(dt: DateTime<Utc>) -> DateTime<Utc> {
    dt
}

fn json_opt<T: serde::Serialize>(v: &Option<T>) -> Option<String> {
    v.as_ref().and_then(|v| serde_json::to_string(v).ok())
}

macro_rules! push_spend_filters {
    ($qb:expr, $db:ty, $f:expr, $ts:path, $way:expr) => {{
        let f = $f;
        let few = $way == Way::FromTheFew && f.tag.is_some();
        let and = <$db>::and(few);
        $qb.push(" WHERE 1=1");
        if let Some(v) = &f.id {
            $qb.push(" AND rl.id = ").push_bind(v.clone());
        }
        if let Some(v) = &f.org_id {
            $qb.push(and).push("rl.org_id = ").push_bind(v.clone());
        }
        if let Some(v) = &f.app_id {
            $qb.push(and).push("rl.app_id = ").push_bind(v.clone());
        }
        if let Some(v) = f.from {
            $qb.push(and).push("rl.created_at >= ").push_bind($ts(v));
        }
        if let Some(v) = f.to {
            $qb.push(and).push("rl.created_at <= ").push_bind($ts(v));
        }
        if let Some(v) = &f.key_id {
            $qb.push(and).push("rl.key_id = ").push_bind(v.clone());
        }
        if let Some(v) = &f.user_id {
            $qb.push(and).push("rl.user_id = ").push_bind(v.clone());
        }
        if let Some(v) = &f.end_user {
            $qb.push(and).push("rl.end_user = ").push_bind(v.clone());
        }
        if let Some(v) = &f.model {
            $qb.push(and).push("rl.model = ").push_bind(v.clone());
        }
        if let Some(v) = &f.provider {
            $qb.push(and).push("rl.provider = ").push_bind(v.clone());
        }
        if let Some(v) = &f.status {
            $qb.push(and).push("rl.status = ").push_bind(v.clone());
        }
        if let Some(v) = &f.tag {
            $qb.push(if few {
                " AND rl.id IN (SELECT ft.request_id FROM request_log_tags ft WHERE "
            } else {
                " AND EXISTS (SELECT 1 FROM request_log_tags ft WHERE ft.request_id = rl.id AND "
            });
            $qb.push("ft.tag = ").push_bind(v.clone()).push(")");
        }
    }};
}

/// `f` over the sums `s`, where they count for it at all ([`sums_count`]).
macro_rules! push_sum_filters {
    ($qb:expr, $f:expr) => {{
        let f = $f;
        let (from, to) = crate::db::sums::days(f.from, f.to);
        $qb.push(" WHERE 1=1");
        if let Some(v) = &f.org_id {
            $qb.push(" AND s.org_id = ").push_bind(v.clone());
        }
        if let Some(v) = from {
            $qb.push(" AND s.day >= ").push_bind(v);
        }
        if let Some(v) = to {
            $qb.push(" AND s.day <= ").push_bind(v);
        }
        if let Some(v) = &f.model {
            $qb.push(" AND s.model = ").push_bind(v.clone());
        }
        if let Some(v) = &f.provider {
            $qb.push(" AND s.provider = ").push_bind(v.clone());
        }
        if let Some(v) = &f.status {
            $qb.push(" AND s.status = ").push_bind(v.clone());
        }
    }};
}

/// Whether a save keeps the window of the limits row `l` it finds.
const SAME_WINDOW: &str = "l.budget_duration IS NOT DISTINCT FROM excluded.budget_duration";

/// `budget_day` of a window that begins at `at`.
fn day_of(at: DateTime<Utc>) -> i32 {
    at.day() as i32
}

macro_rules! impl_management_store {
    ($ty:ty, $db:ty, $sql:path, $ts:path, $day_expr:expr, $hour_expr:expr, $key_expr:expr) => {
        impl $ty {
            /// [`ManagementStore::save_limits`], through the pool or in a transaction.
            pub(crate) async fn write_limits<'e>(
                executor: impl sqlx::Executor<'e, Database = $db>,
                (entity_type, entity_id, org_id): (EntityType, &str, Option<&str>),
                input: &LimitsInput,
                reset_at: Option<DateTime<Utc>>,
                at: DateTime<Utc>,
            ) -> Result<EntityLimits, sqlx::Error> {
                // An alert stays recorded while its budget is still reached: a
                // soft budget raised above the spend, and a hard one raised at
                // all, alert again.
                let sql = $sql(&format!(
                    "INSERT INTO entity_limits AS l (entity_type, entity_id, org_id, max_budget_usd, soft_budget_usd, budget_duration, \
                         spend_usd, budget_reset_at, budget_day, allowed_models, max_parallel_requests, rpm_limit, metadata, created_at, updated_at) \
                     VALUES (?, ?, ?, ?, ?, ?, 0, ?, ?, ?, ?, ?, ?, ?, ?) \
                     ON CONFLICT (entity_type, entity_id) DO UPDATE SET \
                         org_id = excluded.org_id, max_budget_usd = excluded.max_budget_usd, soft_budget_usd = excluded.soft_budget_usd, \
                         budget_duration = excluded.budget_duration, allowed_models = excluded.allowed_models, \
                         max_parallel_requests = excluded.max_parallel_requests, rpm_limit = excluded.rpm_limit, \
                         metadata = excluded.metadata, updated_at = excluded.updated_at, follows_default = FALSE, \
                         spend_usd = CASE WHEN {SAME_WINDOW} THEN l.spend_usd ELSE 0 END, \
                         budget_reset_at = CASE WHEN {SAME_WINDOW} THEN l.budget_reset_at ELSE excluded.budget_reset_at END, \
                         budget_day = CASE WHEN {SAME_WINDOW} THEN l.budget_day ELSE excluded.budget_day END, \
                         soft_budget_alerted_at = CASE WHEN {SAME_WINDOW} AND l.spend_usd + {HAIR} >= excluded.soft_budget_usd THEN l.soft_budget_alerted_at END, \
                         hard_budget_alerted_at = CASE WHEN {SAME_WINDOW} AND excluded.max_budget_usd <= l.max_budget_usd THEN l.hard_budget_alerted_at END \
                     RETURNING {LIMITS_COLS}"
                ));
                let row = sqlx::query_as::<_, LimitsRow>(&sql)
                    .bind(entity_type.as_str())
                    .bind(entity_id)
                    .bind(org_id)
                    .bind(input.max_budget_usd.flatten())
                    .bind(input.soft_budget_usd)
                    .bind(&input.budget_duration)
                    .bind(reset_at)
                    .bind(day_of(at))
                    .bind(json_opt(&input.allowed_models))
                    .bind(input.max_parallel_requests.map(i64::from))
                    .bind(input.rpm_limit.map(i64::from))
                    .bind(json_opt(&input.metadata))
                    .bind(at)
                    .bind(at)
                    .fetch_one(executor)
                    .await?;
                limits_from_row(row).ok_or(sqlx::Error::RowNotFound)
            }

            /// The limits of `entity_id`, as `executor` sees them: a transaction, say.
            pub(crate) async fn read_limits<'e>(executor: impl sqlx::Executor<'e, Database = $db>, entity_type: EntityType, entity_id: &str) -> Result<Option<EntityLimits>, sqlx::Error> {
                let sql = $sql(&format!("SELECT {LIMITS_COLS} FROM entity_limits WHERE entity_type = ? AND entity_id = ?"));
                let row = sqlx::query_as::<_, LimitsRow>(&sql).bind(entity_type.as_str()).bind(entity_id).fetch_optional(executor).await?;
                Ok(row.and_then(limits_from_row))
            }

            /// A transaction for what is `asked` of these limits, a key's only if
            /// `by` may ([`key_change`](Self::key_change)).
            async fn limits_change(&self, entity_type: EntityType, entity_id: &str, by: Option<KeyWriter<'_>>, asked: Asked<'_>) -> Result<crate::db::Transaction<$db>, KeyRefusal> {
                match (entity_type, by) {
                    (EntityType::Key, Some(by)) => Ok(self.key_change(entity_id, by, asked).await?.0),
                    _ => Ok(self.pool().begin().await?),
                }
            }
        }

        #[async_trait]
        impl ManagementStore for $ty {
            // ─── Limits ─────────────────────────────────────────────────
            async fn get_limits(&self, entity_type: EntityType, entity_id: &str) -> Result<Option<EntityLimits>, sqlx::Error> {
                Self::read_limits(self.pool(), entity_type, entity_id).await
            }

            async fn limits_of_each(&self, of: &[(EntityType, String)]) -> Result<Vec<Option<EntityLimits>>, sqlx::Error> {
                if of.is_empty() {
                    return Ok(Vec::new());
                }
                let mut qb = sqlx::QueryBuilder::<$db>::new(format!("SELECT {LIMITS_COLS} FROM entity_limits WHERE "));
                let mut each = qb.separated(" OR ");
                for (entity_type, entity_id) in of {
                    each.push("(entity_type = ").push_bind_unseparated(entity_type.as_str());
                    each.push_unseparated(" AND entity_id = ").push_bind_unseparated(entity_id.as_str()).push_unseparated(")");
                }
                let rows: Vec<LimitsRow> = qb.build_query_as().fetch_all(self.pool()).await?;
                let mut rows: Vec<EntityLimits> = rows.into_iter().filter_map(limits_from_row).collect();
                let mut row_of = |t: EntityType, id: &str| rows.iter().position(|row| row.entity_type == t && row.entity_id == id).map(|at| rows.swap_remove(at));
                Ok(of.iter().map(|(t, id)| row_of(*t, id)).collect())
            }

            async fn list_limits(
                &self,
                org_id: Option<&str>,
                entity_type: Option<EntityType>,
                without_default: &[EntityType],
                page: u32,
                per_page: u32,
            ) -> Result<(Vec<EntityLimits>, u64), sqlx::Error> {
                let narrowed = |select: &str| {
                    let mut qb = sqlx::QueryBuilder::<$db>::new(format!("SELECT {select} FROM entity_limits WHERE 1=1"));
                    if let Some(o) = org_id { qb.push(" AND org_id = ").push_bind(o.to_string()); }
                    if let Some(t) = entity_type { qb.push(" AND entity_type = ").push_bind(t.as_str()); }
                    for t in without_default { qb.push(" AND NOT (follows_default AND entity_type = ").push_bind(t.as_str()).push(")"); }
                    qb
                };
                let (total,): (i64,) = narrowed("COUNT(*)").build_query_as().persistent(false).fetch_one(self.pool()).await?;
                let mut qb = narrowed(&listed(&LISTED_LIMITS));
                qb.push(" ORDER BY created_at DESC, entity_type, entity_id LIMIT ")
                    .push_bind(i64::from(per_page))
                    .push(" OFFSET ")
                    .push_bind(crate::api::pagination::offset(page, per_page) as i64);
                let rows: Vec<LimitsRow> = page_rows(qb.build_query_as().persistent(false).fetch(self.pool()), MOST_OF_A_PAGE).await?;
                Ok((rows.into_iter().filter_map(limits_from_row).collect(), total.max(0) as u64))
            }

            async fn limits_of(&self, entity_type: EntityType, entity_ids: &[String]) -> Result<Vec<EntityLimits>, sqlx::Error> {
                if entity_ids.is_empty() {
                    return Ok(Vec::new());
                }
                let mut qb = sqlx::QueryBuilder::<$db>::new(format!("SELECT {} FROM entity_limits WHERE entity_type = ", listed(&LISTED_LIMITS)));
                qb.push_bind(entity_type.as_str()).push(" AND entity_id IN (");
                let mut ids = qb.separated(", ");
                for id in entity_ids {
                    ids.push_bind(id.clone());
                }
                ids.push_unseparated(")");
                let rows: Vec<LimitsRow> = page_rows(qb.build_query_as().fetch(self.pool()), MOST_OF_A_PAGE).await?;
                Ok(rows.into_iter().filter_map(limits_from_row).collect())
            }

            async fn list_organizations(&self, q: Option<&str>, unless_empty: Option<&str>, page: u32, per_page: u32) -> Result<(Vec<(String, Listed<String>)>, u64), sqlx::Error> {
                let narrowed = |select: &str| {
                    let mut qb = sqlx::QueryBuilder::<$db>::new(format!("SELECT {select} FROM organizations o WHERE (o.id <> "));
                    qb.push_bind(unless_empty.unwrap_or_default().to_string()).push(" OR EXISTS (SELECT 1 FROM organization_members m WHERE m.org_id = o.id))");
                    if let Some(text) = q {
                        for (before, column, begins) in [(" AND (", "o.name", " > 0"), (" OR ", "o.id", " = 1)")] {
                            qb.push(before).push(<$db>::WITHIN).push("(LOWER(").push(column).push("), LOWER(").push_bind(text.to_string()).push("))").push(begins);
                        }
                    }
                    qb
                };
                let (total,): (i64,) = narrowed("COUNT(*)").build_query_as().persistent(false).fetch_one(self.pool()).await?;
                let mut qb = narrowed(&listed(&[Col::As("o.id"), Col::name("o.name")]));
                qb.push(" ORDER BY o.created_at DESC, o.id LIMIT ")
                    .push_bind(i64::from(per_page))
                    .push(" OFFSET ")
                    .push_bind(crate::api::pagination::offset(page, per_page) as i64);
                let rows: Vec<(String, String, Option<String>)> = qb.build_query_as().persistent(false).fetch_all(self.pool()).await?;
                Ok((rows.into_iter().map(|(id, name, cut)| (id, Listed { row: name, left_out: names(cut) })).collect(), total.max(0) as u64))
            }

            async fn save_limits(
                &self,
                entity_type: EntityType,
                entity_id: &str,
                org_id: Option<&str>,
                input: &LimitsInput,
                reset_at: Option<DateTime<Utc>>,
                at: DateTime<Utc>,
                by: Option<KeyWriter<'_>>,
            ) -> Result<EntityLimits, KeyRefusal> {
                let mut tx = self.limits_change(entity_type, entity_id, by, Asked::Limits(input)).await?;
                let limits = Self::write_limits(&mut *tx, (entity_type, entity_id, org_id), input, reset_at, at).await?;
                tx.commit().await?;
                Ok(limits)
            }

            async fn insert_limits(&self, l: &EntityLimits) -> Result<bool, sqlx::Error> {
                let sql = $sql(
                    "INSERT INTO entity_limits (entity_type, entity_id, org_id, max_budget_usd, soft_budget_usd, \
                     budget_duration, spend_usd, budget_reset_at, soft_budget_alerted_at, hard_budget_alerted_at, \
                     allowed_models, max_parallel_requests, rpm_limit, metadata, follows_default, budget_day, created_at, updated_at) \
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) \
                     ON CONFLICT (entity_type, entity_id) DO NOTHING",
                );
                let added = sqlx::query(&sql)
                    .bind(l.entity_type.as_str())
                    .bind(&l.entity_id)
                    .bind(&l.org_id)
                    .bind(l.max_budget_usd)
                    .bind(l.soft_budget_usd)
                    .bind(&l.budget_duration)
                    .bind(l.spend_usd)
                    .bind(l.budget_reset_at)
                    .bind(l.soft_budget_alerted_at)
                    .bind(l.hard_budget_alerted_at)
                    .bind(json_opt(&l.allowed_models))
                    .bind(l.max_parallel_requests.map(i64::from))
                    .bind(l.rpm_limit.map(i64::from))
                    .bind(json_opt(&l.metadata))
                    .bind(l.follows_default)
                    .bind(l.budget_day.map(|day| day as i32))
                    .bind(l.created_at)
                    .bind(l.updated_at)
                    .execute(self.pool())
                    .await?;
                Ok(added.rows_affected() > 0)
            }

            async fn follow_default(
                &self,
                entity_type: EntityType,
                entity_id: &str,
                org_id: &str,
                default: &DefaultBudget,
                reset_at: Option<DateTime<Utc>>,
                at: DateTime<Utc>,
            ) -> Result<Option<EntityLimits>, sqlx::Error> {
                // One statement, whether the row is there or not: of two first
                // requests one makes it, and what either holds on it stays.
                let sql = $sql(&format!(
                    "INSERT INTO entity_limits AS l (entity_type, entity_id, org_id, max_budget_usd, budget_duration, budget_reset_at, \
                         budget_day, spend_usd, follows_default, created_at, updated_at) \
                     SELECT ?, ?, o.id, ?, ?, ?, ?, 0, TRUE, ?, ? FROM organizations o WHERE o.id = ? \
                     ON CONFLICT (entity_type, entity_id) DO UPDATE SET \
                         max_budget_usd = excluded.max_budget_usd, budget_duration = excluded.budget_duration, updated_at = excluded.updated_at, \
                         budget_reset_at = CASE WHEN {SAME_WINDOW} THEN l.budget_reset_at ELSE excluded.budget_reset_at END, \
                         budget_day = CASE WHEN {SAME_WINDOW} THEN l.budget_day ELSE excluded.budget_day END, \
                         hard_budget_alerted_at = CASE WHEN excluded.max_budget_usd <= l.max_budget_usd THEN l.hard_budget_alerted_at END \
                     WHERE l.follows_default \
                     RETURNING {LIMITS_COLS}"
                ));
                let row = sqlx::query_as::<_, LimitsRow>(&sql)
                    .bind(entity_type.as_str())
                    .bind(entity_id)
                    .bind(default.max_usd)
                    .bind(&default.duration)
                    .bind(reset_at)
                    .bind(day_of(at))
                    .bind(at)
                    .bind(at)
                    .bind(org_id)
                    .fetch_optional(self.pool())
                    .await?;
                Ok(row.and_then(limits_from_row))
            }

            async fn restart_limits(
                &self,
                entity_type: EntityType,
                entity_id: &str,
                budget_duration: Option<&str>,
                reset_at: Option<DateTime<Utc>>,
                at: DateTime<Utc>,
                by: Option<KeyWriter<'_>>,
            ) -> Result<Option<EntityLimits>, KeyRefusal> {
                let mut tx = self.limits_change(entity_type, entity_id, by, Asked::SpendFromNothing).await?;
                let sql = $sql(&format!(
                    "UPDATE entity_limits SET spend_usd = 0, soft_budget_alerted_at = NULL, hard_budget_alerted_at = NULL, \
                         budget_reset_at = ?, budget_day = ?, updated_at = ? \
                     WHERE entity_type = ? AND entity_id = ? AND budget_duration IS NOT DISTINCT FROM ? \
                     RETURNING {LIMITS_COLS}"
                ));
                let row = sqlx::query_as::<_, LimitsRow>(&sql)
                    .bind(reset_at)
                    .bind(day_of(at))
                    .bind(at)
                    .bind(entity_type.as_str())
                    .bind(entity_id)
                    .bind(budget_duration)
                    .fetch_optional(&mut *tx)
                    .await?;
                tx.commit().await?;
                Ok(row.and_then(limits_from_row))
            }

            async fn delete_limits(&self, entity_type: EntityType, entity_id: &str, by: Option<KeyWriter<'_>>) -> Result<bool, KeyRefusal> {
                let mut tx = self.limits_change(entity_type, entity_id, by, Asked::NoLimits).await?;
                let sql = $sql("DELETE FROM entity_limits WHERE entity_type = ? AND entity_id = ?");
                let r = sqlx::query(&sql).bind(entity_type.as_str()).bind(entity_id).execute(&mut *tx).await?;
                tx.commit().await?;
                Ok(r.rows_affected() > 0)
            }

            async fn roll_limits_window(
                &self,
                entity_type: EntityType,
                entity_id: &str,
                expected_reset_at: Option<DateTime<Utc>>,
                next_reset_at: Option<DateTime<Utc>>,
                day: Option<u32>,
            ) -> Result<bool, sqlx::Error> {
                let sql = $sql(
                    "UPDATE entity_limits SET spend_usd = 0, soft_budget_alerted_at = NULL, hard_budget_alerted_at = NULL, \
                         budget_reset_at = ?, budget_day = ?, updated_at = ? \
                     WHERE entity_type = ? AND entity_id = ? AND budget_reset_at IS NOT DISTINCT FROM ?",
                );
                let r = sqlx::query(&sql)
                    .bind(next_reset_at)
                    .bind(day.map(|day| day as i32))
                    .bind(Utc::now())
                    .bind(entity_type.as_str())
                    .bind(entity_id)
                    .bind(expected_reset_at)
                    .execute(self.pool())
                    .await?;
                Ok(r.rows_affected() > 0)
            }

            async fn reserve_limits_spend(&self, entity_type: EntityType, entity_id: &str, amount: f64) -> Result<bool, sqlx::Error> {
                let sql = $sql(&format!(
                    "UPDATE entity_limits SET spend_usd = spend_usd + ? WHERE entity_type = ? AND entity_id = ? AND {}",
                    fits("spend_usd", "?", "max_budget_usd")
                ));
                let r = sqlx::query(&sql)
                    .bind(amount)
                    .bind(entity_type.as_str())
                    .bind(entity_id)
                    .bind(amount)
                    .execute(self.pool())
                    .await?;
                Ok(r.rows_affected() == 1)
            }

            async fn charge_limits_spend(&self, entity_type: EntityType, entity_id: &str, delta: f64) -> Result<Option<f64>, sqlx::Error> {
                // Never below zero: a refund for a job charged before the
                // window reset would otherwise leave the new window in credit.
                let greatest = if stringify!($db).contains("Postgres") { "GREATEST" } else { "MAX" };
                let sql = $sql(&format!(
                    "UPDATE entity_limits SET spend_usd = {greatest}(spend_usd + ?, 0) \
                     WHERE entity_type = ? AND entity_id = ? RETURNING spend_usd"
                ));
                let row: Option<(f64,)> = sqlx::query_as(&sql)
                    .bind(delta)
                    .bind(entity_type.as_str())
                    .bind(entity_id)
                    .fetch_optional(self.pool())
                    .await?;
                Ok(row.map(|r| r.0))
            }

            async fn mark_budget_alerted(&self, entity_type: EntityType, entity_id: &str, budget: BudgetKind, at: DateTime<Utc>) -> Result<bool, sqlx::Error> {
                let mark = match budget {
                    BudgetKind::Soft => "soft_budget_alerted_at",
                    BudgetKind::Hard => "hard_budget_alerted_at",
                };
                let sql = $sql(&format!("UPDATE entity_limits SET {mark} = ? WHERE entity_type = ? AND entity_id = ? AND {mark} IS NULL"));
                let r = sqlx::query(&sql).bind(at).bind(entity_type.as_str()).bind(entity_id).execute(self.pool()).await?;
                Ok(r.rows_affected() > 0)
            }

            // ─── End users ──────────────────────────────────────────────
            async fn get_end_user(&self, org_id: &str, end_user_id: &str) -> Result<Option<EndUser>, sqlx::Error> {
                let sql = $sql(&format!("SELECT {END_USER_COLS} FROM end_users WHERE org_id = ? AND end_user_id = ?"));
                let row = sqlx::query_as::<_, EndUserRow>(&sql).bind(org_id).bind(end_user_id).fetch_optional(self.pool()).await?;
                Ok(row.map(end_user_from_row))
            }

            async fn list_end_users(&self, org_id: &str, page: u32, per_page: u32) -> Result<(Vec<EndUser>, u64), sqlx::Error> {
                let sql = $sql("SELECT COUNT(*) FROM end_users WHERE org_id = ?");
                let (total,): (i64,) = sqlx::query_as(&sql).bind(org_id).persistent(false).fetch_one(self.pool()).await?;
                let sql = $sql(&format!(
                    "SELECT {} FROM end_users WHERE org_id = ? ORDER BY created_at DESC, end_user_id LIMIT ? OFFSET ?",
                    listed(&LISTED_END_USER)
                ));
                let rows = sqlx::query_as::<_, EndUserRow>(&sql)
                    .bind(org_id)
                    .bind(i64::from(per_page))
                    .bind(crate::api::pagination::offset(page, per_page) as i64)
                    .persistent(false)
                    .fetch(self.pool());
                let rows = page_rows(rows, MOST_OF_A_PAGE).await?;
                Ok((rows.into_iter().map(end_user_from_row).collect(), total.max(0) as u64))
            }

            async fn insert_end_user(&self, u: &EndUser) -> Result<bool, sqlx::Error> {
                let sql = $sql(
                    "INSERT INTO end_users (org_id, end_user_id, alias, blocked, metadata, created_at, updated_at, last_seen_at) \
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?) ON CONFLICT (org_id, end_user_id) DO NOTHING",
                );
                let added = sqlx::query(&sql)
                    .bind(&u.org_id)
                    .bind(&u.id)
                    .bind(&u.alias)
                    .bind(u.blocked)
                    .bind(json_opt(&u.metadata))
                    .bind(u.created_at)
                    .bind(u.updated_at)
                    .bind(u.last_seen_at)
                    .execute(self.pool())
                    .await?;
                Ok(added.rows_affected() > 0)
            }

            async fn update_end_user(&self, org_id: &str, end_user_id: &str, change: &UpdateEndUserRequest, at: DateTime<Utc>) -> Result<Option<EndUser>, sqlx::Error> {
                let sql = $sql(&format!(
                    "UPDATE end_users SET alias = CASE WHEN ? THEN ? ELSE alias END, blocked = COALESCE(?, blocked), \
                         metadata = CASE WHEN ? THEN ? ELSE metadata END, updated_at = ? \
                     WHERE org_id = ? AND end_user_id = ? RETURNING {END_USER_COLS}"
                ));
                let row = sqlx::query_as::<_, EndUserRow>(&sql)
                    .bind(change.alias.is_some())
                    // An empty alias takes the alias away, as `null` does.
                    .bind(change.alias.as_ref().and_then(|a| a.as_deref()).filter(|a| !a.is_empty()))
                    .bind(change.blocked)
                    .bind(change.metadata.is_some())
                    .bind(change.metadata.as_ref().and_then(json_opt))
                    .bind(at)
                    .bind(org_id)
                    .bind(end_user_id)
                    .fetch_optional(self.pool())
                    .await?;
                Ok(row.map(end_user_from_row))
            }

            async fn set_end_user_blocked(&self, org_id: &str, end_user_id: &str, blocked: bool, at: DateTime<Utc>) -> Result<EndUser, sqlx::Error> {
                let sql = $sql(&format!(
                    "INSERT INTO end_users (org_id, end_user_id, blocked, created_at, updated_at) VALUES (?, ?, ?, ?, ?) \
                     ON CONFLICT (org_id, end_user_id) DO UPDATE SET blocked = excluded.blocked, updated_at = excluded.updated_at \
                     RETURNING {END_USER_COLS}"
                ));
                let row = sqlx::query_as::<_, EndUserRow>(&sql)
                    .bind(org_id)
                    .bind(end_user_id)
                    .bind(blocked)
                    .bind(at)
                    .bind(at)
                    .fetch_one(self.pool())
                    .await?;
                Ok(end_user_from_row(row))
            }

            async fn delete_end_user(&self, org_id: &str, end_user_id: &str) -> Result<bool, sqlx::Error> {
                let sql = $sql("DELETE FROM end_users WHERE org_id = ? AND end_user_id = ?");
                let r = sqlx::query(&sql).bind(org_id).bind(end_user_id).execute(self.pool()).await?;
                Ok(r.rows_affected() > 0)
            }

            async fn touch_end_user(&self, org_id: &str, end_user_id: &str, at: DateTime<Utc>) -> Result<(), sqlx::Error> {
                let sql = $sql(
                    "INSERT INTO end_users (org_id, end_user_id, blocked, created_at, updated_at, last_seen_at) \
                     VALUES (?, ?, ?, ?, ?, ?) \
                     ON CONFLICT (org_id, end_user_id) DO UPDATE SET last_seen_at = excluded.last_seen_at",
                );
                sqlx::query(&sql)
                    .bind(org_id)
                    .bind(end_user_id)
                    .bind(false)
                    .bind(at)
                    .bind(at)
                    .bind(at)
                    .execute(self.pool())
                    .await?;
                Ok(())
            }

            // ─── Spend ──────────────────────────────────────────────────
            async fn spend_report(&self, filter: &SpendFilter, group_by: SpendGroupBy) -> Result<(Vec<SpendReportRow>, bool), sqlx::Error> {
                let by_time = matches!(group_by, SpendGroupBy::Hour | SpendGroupBy::Day);
                let (group, join, order) = match group_by {
                    // Latest first, so that the limit keeps those; turned round below.
                    SpendGroupBy::Hour => ($hour_expr, "", "deleted DESC, grp DESC"),
                    SpendGroupBy::Day => ($day_expr, "", "grp DESC"),
                    SpendGroupBy::Tag => ("t.tag", " JOIN request_log_tags t ON t.request_id = rl.id", "cost DESC, grp ASC"),
                    SpendGroupBy::Key => ($key_expr, "", "cost DESC, grp ASC, org ASC"),
                    g => (group_column(g), "", "cost DESC, grp ASC, org ASC"),
                };
                // Over every organization, each of these is one organization's: two may have an end user of the same id.
                let whose = filter.org_id.is_none() && matches!(group_by, SpendGroupBy::App | SpendGroupBy::Key | SpendGroupBy::User | SpendGroupBy::EndUser);
                let (org, sums_org) = if whose { ("rl.org_id", "s.org_id") } else { ("CAST(NULL AS TEXT)", "CAST(NULL AS TEXT)") };
                // Grouped by a column that is always empty too, SQLite would sort the rows instead of reading them from an index that has them in order.
                let by = if whose { " GROUP BY 1, 2" } else { " GROUP BY 1" };
                let mut qb = sqlx::QueryBuilder::<$db>::new(format!(
                    "SELECT grp, org, deleted, CAST(SUM(requests) AS BIGINT) AS requests, CAST(SUM(failed) AS BIGINT) AS failed, SUM(cost) AS cost FROM ( \
                     SELECT {group} AS grp, {org} AS org, FALSE AS deleted, COUNT(*) AS requests, \
                     COALESCE(SUM(CASE WHEN rl.status = 'failed' THEN 1 ELSE 0 END), 0) AS failed, \
                     COALESCE(SUM(rl.cost_usd), 0.0) AS cost \
                     FROM request_logs rl{join}"
                ));
                push_spend_filters!(qb, $db, filter, $ts, Way::FromTheFew);
                qb.push(by);
                if sums_count(filter) {
                    let known = sum_column(group_by);
                    qb.push(format!(
                        " UNION ALL SELECT {}, {sums_org}, {}, SUM(s.requests), SUM(CASE WHEN s.status = 'failed' THEN s.requests ELSE 0 END), SUM(s.cost_usd) \
                         FROM request_log_sums s",
                        known.unwrap_or("CAST(NULL AS TEXT)"),
                        if known.is_some() { "FALSE" } else { "TRUE" },
                    ));
                    push_sum_filters!(qb, filter);
                    qb.push(by);
                }
                // One more than is listed tells whether any are left out.
                qb.push(format!(") AS each_of GROUP BY grp, org, deleted ORDER BY {order} LIMIT {}", MAX_SPEND_GROUPS + 1));
                let mut rows: Vec<SpendRow> = qb.build_query_as().persistent(false).fetch_all(self.pool()).await?;
                let truncated = rows.len() > MAX_SPEND_GROUPS;
                rows.truncate(MAX_SPEND_GROUPS);
                if by_time {
                    rows.reverse();
                }
                let data = rows
                    .into_iter()
                    .map(|r| SpendReportRow {
                        group: r.grp,
                        name: None,
                        org_id: r.org,
                        org_name: None,
                        deleted: r.deleted,
                        requests: r.requests.max(0) as u64,
                        failed_requests: r.failed.max(0) as u64,
                        cost_usd: r.cost,
                    })
                    .collect();
                Ok((data, truncated))
            }

            async fn spend_totals(&self, filter: &SpendFilter) -> Result<(u64, f64), sqlx::Error> {
                let mut qb = sqlx::QueryBuilder::<$db>::new(
                    "SELECT CAST(SUM(requests) AS BIGINT), SUM(cost) FROM (SELECT COUNT(*) AS requests, COALESCE(SUM(rl.cost_usd), 0.0) AS cost FROM request_logs rl",
                );
                push_spend_filters!(qb, $db, filter, $ts, Way::FromTheFew);
                if sums_count(filter) {
                    qb.push(" UNION ALL SELECT COALESCE(SUM(s.requests), 0), COALESCE(SUM(s.cost_usd), 0.0) FROM request_log_sums s");
                    push_sum_filters!(qb, filter);
                }
                let (requests, cost): (i64, f64) = qb.push(") AS each_of").build_query_as().persistent(false).fetch_one(self.pool()).await?;
                Ok((requests.max(0) as u64, cost))
            }

            async fn spend_logs(&self, filter: &SpendFilter, errors_of: Option<&str>, page: u32, per_page: u32) -> Result<(Vec<SpendLogEntry>, u64), sqlx::Error> {
                let mut cq = sqlx::QueryBuilder::<$db>::new("SELECT COUNT(*) FROM request_logs rl");
                push_spend_filters!(cq, $db, filter, $ts, Way::FromTheFew);
                let (total,): (i64,) = cq.build_query_as().persistent(false).fetch_one(self.pool()).await?;

                let offset = crate::api::pagination::offset(page, per_page) as i64;
                let mut qb = sqlx::QueryBuilder::<$db>::new(
                    "SELECT rl.id, rl.created_at, rl.model, rl.provider, rl.media_type, rl.status, rl.cost_usd, \
                     rl.latency_ms, rl.org_id, rl.app_id, rl.key_id, rl.user_id, rl.end_user, rl.cache_hit, CASE WHEN ",
                );
                match errors_of {
                    Some(user) => {
                        qb.push("rl.user_id = ").push_bind(user.to_string());
                        qb.push(" OR rl.key_id IN (SELECT id FROM api_keys WHERE owner_user_id = ").push_bind(user.to_string()).push(")");
                    }
                    None => {
                        qb.push("TRUE");
                    }
                }
                // So many characters at most leave the database, and fewer bytes the store.
                qb.push(format!(" THEN substr(rl.error, 1, {MOST_OF_AN_ERROR}) END AS error FROM request_logs rl"));
                push_spend_filters!(qb, $db, filter, $ts, Way::to_a_page_of(total));
                qb.push(" ORDER BY rl.created_at DESC, rl.")
                    .push(<$db>::IN_TURN)
                    .push(" DESC LIMIT ")
                    .push_bind(per_page as i64)
                    .push(" OFFSET ")
                    .push_bind(offset);
                let rows: Vec<SpendLogRow> = qb.build_query_as().persistent(false).fetch_all(self.pool()).await?;

                let mut tags: std::collections::HashMap<String, Vec<String>> = std::collections::HashMap::new();
                if !rows.is_empty() {
                    let mut tq = sqlx::QueryBuilder::<$db>::new("SELECT request_id, tag FROM request_log_tags WHERE request_id IN (");
                    let mut sep = tq.separated(", ");
                    for r in &rows {
                        sep.push_bind(r.id.clone());
                    }
                    sep.push_unseparated(") ORDER BY tag");
                    let pairs: Vec<(String, String)> = tq.build_query_as().fetch_all(self.pool()).await?;
                    for (rid, tag) in pairs {
                        tags.entry(rid).or_default().push(tag);
                    }
                }

                let data = rows
                    .into_iter()
                    .map(|r| SpendLogEntry {
                        tags: tags.remove(&r.id).unwrap_or_default(),
                        id: r.id,
                        created_at: r.created_at,
                        model: r.model,
                        provider: r.provider,
                        media_type: r.media_type,
                        status: r.status,
                        cost_usd: r.cost_usd,
                        latency_ms: r.latency_ms,
                        org_id: r.org_id,
                        org_name: None,
                        app_id: r.app_id,
                        app_name: None,
                        key_id: r.key_id,
                        key_name: None,
                        user_id: r.user_id,
                        user_email: None,
                        end_user: r.end_user,
                        cache_hit: r.cache_hit,
                        error: r.error.map(|error| beginning(error, MOST_OF_AN_ERROR)),
                    })
                    .collect();
                Ok((data, total.max(0) as u64))
            }

            // ─── Runtime models ─────────────────────────────────────────
            async fn list_runtime_models(&self) -> Result<Vec<StoredRuntimeModel>, sqlx::Error> {
                let rows = sqlx::query_as::<_, RuntimeModelRow>(
                    "SELECT id, schema_json, updated_by, created_at, updated_at FROM runtime_models ORDER BY id",
                )
                .fetch_all(self.pool())
                .await?;
                Ok(rows
                    .into_iter()
                    .map(|r| StoredRuntimeModel {
                        id: r.id,
                        schema_json: r.schema_json,
                        updated_by: r.updated_by,
                        created_at: r.created_at,
                        updated_at: r.updated_at,
                    })
                    .collect())
            }

            async fn upsert_runtime_model(&self, id: &str, schema_json: &str, updated_by: Option<&str>) -> Result<(), sqlx::Error> {
                let now = Utc::now();
                let sql = $sql(
                    "INSERT INTO runtime_models (id, schema_json, updated_by, created_at, updated_at) VALUES (?, ?, ?, ?, ?) \
                     ON CONFLICT (id) DO UPDATE SET schema_json = excluded.schema_json, \
                     updated_by = excluded.updated_by, updated_at = excluded.updated_at",
                );
                sqlx::query(&sql).bind(id).bind(schema_json).bind(updated_by).bind(now).bind(now).execute(self.pool()).await?;
                Ok(())
            }

            async fn delete_runtime_model(&self, id: &str) -> Result<bool, sqlx::Error> {
                let sql = $sql("DELETE FROM runtime_models WHERE id = ?");
                let r = sqlx::query(&sql).bind(id).execute(self.pool()).await?;
                Ok(r.rows_affected() > 0)
            }

            async fn list_model_states(&self) -> Result<Vec<(String, bool)>, sqlx::Error> {
                sqlx::query_as::<_, (String, bool)>("SELECT model_id, disabled FROM model_states ORDER BY model_id")
                    .fetch_all(self.pool())
                    .await
            }

            async fn set_model_state(&self, model_id: &str, disabled: bool) -> Result<(), sqlx::Error> {
                let sql = $sql(
                    "INSERT INTO model_states (model_id, disabled, updated_at) VALUES (?, ?, ?) \
                     ON CONFLICT (model_id) DO UPDATE SET disabled = excluded.disabled, updated_at = excluded.updated_at",
                );
                sqlx::query(&sql).bind(model_id).bind(disabled).bind(Utc::now()).execute(self.pool()).await?;
                Ok(())
            }

            // ─── Provider configs ───────────────────────────────────────
            async fn list_provider_configs(&self) -> Result<Vec<StoredProviderConfig>, sqlx::Error> {
                let rows = sqlx::query_as::<_, ProviderConfigRow>(&format!(
                    "SELECT {PROVIDER_CONFIG_COLS} FROM provider_configs ORDER BY provider"
                ))
                .fetch_all(self.pool())
                .await?;
                Ok(rows.into_iter().map(provider_config_from_row).collect())
            }

            async fn get_provider_config(&self, provider: &str) -> Result<Option<StoredProviderConfig>, sqlx::Error> {
                let sql = $sql(&format!("SELECT {PROVIDER_CONFIG_COLS} FROM provider_configs WHERE provider = ?"));
                let row = sqlx::query_as::<_, ProviderConfigRow>(&sql).bind(provider).fetch_optional(self.pool()).await?;
                Ok(row.map(provider_config_from_row))
            }

            async fn upsert_provider_config(&self, c: &StoredProviderConfig) -> Result<(), sqlx::Error> {
                let sql = $sql(
                    "INSERT INTO provider_configs (provider, ciphertext, nonce, display_hint, settings_json, created_at, updated_at) \
                     VALUES (?, ?, ?, ?, ?, ?, ?) \
                     ON CONFLICT (provider) DO UPDATE SET ciphertext = excluded.ciphertext, nonce = excluded.nonce, \
                     display_hint = excluded.display_hint, settings_json = excluded.settings_json, updated_at = excluded.updated_at",
                );
                sqlx::query(&sql)
                    .bind(&c.provider)
                    .bind(&c.ciphertext)
                    .bind(&c.nonce)
                    .bind(&c.display_hint)
                    .bind(&c.settings_json)
                    .bind(c.created_at)
                    .bind(c.updated_at)
                    .execute(self.pool())
                    .await?;
                Ok(())
            }

            async fn reseal_provider_config(&self, read: &StoredProviderConfig, sealed: &StoredProviderConfig) -> Result<bool, sqlx::Error> {
                // A save since the read rewrote one of these at least: new keys
                // come with a new nonce, new settings with a new text.
                let sql = $sql(
                    "UPDATE provider_configs SET ciphertext = ?, nonce = ?, settings_json = ? \
                     WHERE provider = ? AND settings_json = ? AND COALESCE(ciphertext, '') = ? AND COALESCE(nonce, '') = ?",
                );
                let r = sqlx::query(&sql)
                    .bind(&sealed.ciphertext)
                    .bind(&sealed.nonce)
                    .bind(&sealed.settings_json)
                    .bind(&read.provider)
                    .bind(&read.settings_json)
                    .bind(read.ciphertext.as_deref().unwrap_or(""))
                    .bind(read.nonce.as_deref().unwrap_or(""))
                    .execute(self.pool())
                    .await?;
                Ok(r.rows_affected() > 0)
            }

            async fn delete_provider_config(&self, provider: &str) -> Result<bool, sqlx::Error> {
                let sql = $sql("DELETE FROM provider_configs WHERE provider = ?");
                let r = sqlx::query(&sql).bind(provider).execute(self.pool()).await?;
                Ok(r.rows_affected() > 0)
            }

            // ─── Gateway settings ───────────────────────────────────────
            async fn get_setting(&self, key: &str) -> Result<Option<String>, sqlx::Error> {
                let sql = $sql("SELECT value_json FROM gateway_settings WHERE key = ?");
                let row: Option<(String,)> = sqlx::query_as(&sql).bind(key).fetch_optional(self.pool()).await?;
                Ok(row.map(|r| r.0))
            }

            async fn set_setting(&self, key: &str, value_json: &str) -> Result<(), sqlx::Error> {
                let sql = $sql(
                    "INSERT INTO gateway_settings (key, value_json, updated_at) VALUES (?, ?, ?) \
                     ON CONFLICT (key) DO UPDATE SET value_json = excluded.value_json, updated_at = excluded.updated_at",
                );
                sqlx::query(&sql).bind(key).bind(value_json).bind(Utc::now()).execute(self.pool()).await?;
                Ok(())
            }

            async fn delete_setting(&self, key: &str) -> Result<bool, sqlx::Error> {
                let sql = $sql("DELETE FROM gateway_settings WHERE key = ?");
                let r = sqlx::query(&sql).bind(key).execute(self.pool()).await?;
                Ok(r.rows_affected() > 0)
            }
        }
    };
}

impl_management_store!(
    SqliteDatabase,
    sqlx::Sqlite,
    identity_sql,
    sqlite_ts,
    "substr(rl.created_at, 1, 10)",
    "strftime('%Y-%m-%dT%H:00:00Z', rl.created_at)",
    // SQLite would read an index that has the requests in the order of their keys, and look each up in the table for what it
    // cost. Behind a `+` a column is in none, and it reads the one that has the cost as well.
    "+rl.key_id"
);
impl_management_store!(
    PostgresDatabase,
    sqlx::Postgres,
    pg_sql,
    pg_ts,
    "to_char(rl.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD')",
    "to_char(rl.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24\":00:00Z\"')",
    "rl.key_id"
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pg_placeholders_are_numbered_in_order() {
        assert_eq!(pg_sql("a = ? AND b = ? OR c = ?"), "a = $1 AND b = $2 OR c = $3");
        assert_eq!(pg_sql("no params"), "no params");
    }

    #[test]
    fn sqlite_timestamps_match_the_request_log_format() {
        use chrono::TimeZone;
        let t = Utc.with_ymd_and_hms(2026, 10, 12, 8, 5, 9).unwrap();
        assert_eq!(sqlite_ts(t), "2026-10-12 08:05:09");
    }
}
