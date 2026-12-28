//! What the list pages read, on the SQLite and Postgres stores: generations,
//! the request log, the audit log, and the figures over the request log.
//!
//! One body serves both databases ([`lists!`]): they build their own
//! placeholders, and only the few things they spell differently are passed
//! in. Every page is newest first, and rows of one moment (SQLite keeps whole
//! seconds) come in one order on every page ([`Dialect::IN_TURN`]).
//!
//! What a list finds is asked each time as if for the first (`persistent(false)`).
//! Postgres keeps a plan with a statement that stays prepared, and from its sixth
//! use on that may be one for the average organization, with which the lists of
//! the largest took eight times as long, and those of a rare customer a hundred
//! times. It costs a round trip. What is looked up by its id, and what a generation
//! asks on its way, needs no other plan and stays prepared.

use chrono::{DateTime, Utc};
use futures::TryStreamExt as _;
use sqlx::{FromRow as _, QueryBuilder, Row as _};

use super::listed::{listed, page_rows, Col, Dialect, Way, MOST_LISTED, MOST_OF_A_PAGE};
use super::rows::*;
use super::sqlite::compute_percentiles;
use super::traits::{EXPORT_BATCH_BYTES, EXPORT_BATCH_ROWS};
use super::{
    ApiKeyFilter, AuditLogOrg, ExportBatch, ExportFrom, GenerationFilter, NameOf, Named, PostgresDatabase, RecentOf, RequestLogFilter, RowAfter,
    SqliteDatabase, TenantAuditFilter,
};
use crate::types::*;

const AUDIT_LOG_COLS: &str = "id, actor_key_id, actor_user_id, actor_label, action, target_type, target_id, before_json, after_json, created_at, org_id";

/// The same in a list.
const LISTED_AUDIT_LOG: [Col; 10] = [
    Col::As("id"),
    Col::As("actor_key_id, actor_user_id"),
    Col::name("actor_label"),
    Col::As("action"),
    Col::As("target_type"),
    Col::name("target_id"),
    Col::text("before_json"),
    Col::text("after_json"),
    Col::As("created_at"),
    Col::As("org_id"),
];

/// [`REQUEST_LOG_COLS`] in a list.
const LISTED_REQUEST_LOG: [Col; 12] = [
    Col::As("id"),
    Col::As("model"),
    Col::As("provider"),
    Col::As("status"),
    Col::As("media_type"),
    Col::As("cost_usd"),
    Col::As("latency_ms"),
    Col::text("error"),
    Col::text("metadata"),
    Col::As("created_at"),
    Col::As("cache_hit"),
    Col::As("key_id, user_id, end_user"),
];

/// [`API_KEY_COLS`] in a list, with when a request was last made with each: the
/// newest of a key's rows in the request log, which an index has at hand.
const LISTED_API_KEY: [Col; 6] = [
    Col::As("id, key_hash, key_prefix, created_at, expires_at, is_active, token_quota, tokens_used, rpm_limit"),
    Col::name("name"),
    Col::name("scopes"),
    Col::url("webhook_url"),
    Col::As("owner_user_id, org_id, app_id, public_id, revoked_at"),
    Col::As("(SELECT MAX(l.created_at) FROM request_logs l WHERE l.org_id = api_keys.org_id AND l.key_id = api_keys.id) AS last_used_at"),
];

/// How many names one statement asks for.
const NAMES_AT_ONCE: usize = 500;

/// The most bytes that a generation's `metadata` has in a list beside its
/// request, which has [`MOST_LISTED`]: the files of a job and what became of it.
const MOST_OF_THE_REST: usize = 2 * MOST_LISTED;

/// [`GENERATION_COLS`] in a list. Of a large `metadata` the database has made
/// `rest`, which is all of it but the request, and `request_bytes`.
fn listed_generation() -> String {
    listed(&[
        Col::As("id, key_id, model, provider, media_type, status, progress"),
        Col::text("provider_job_id"),
        Col::text("result_url"),
        Col::text("error_message"),
        Col::As("cost_usd, created_at, completed_at"),
        Col::Own {
            read: format!(
                "CASE WHEN octet_length(metadata) <= {MOST_LISTED} THEN metadata \
                 WHEN octet_length(rest) <= {MOST_OF_THE_REST} THEN CASE WHEN request_bytes > {MOST_LISTED} THEN rest ELSE metadata END END AS metadata"
            ),
            left_out: format!(
                "CASE WHEN metadata IS NULL OR octet_length(metadata) <= {MOST_LISTED} THEN '' \
                 WHEN rest IS NULL OR octet_length(rest) > {MOST_OF_THE_REST} THEN 'metadata ' \
                 WHEN request_bytes > {MOST_LISTED} THEN 'metadata.request ' ELSE '' END"
            ),
        },
        Col::As("org_id, app_id, files_deleted_at, files_deleted_reason, files_left"),
    ])
}

/// A generation as a list reads it. Its metadata is text until [`read`](Self::read)
/// makes it JSON, which can take ninety times the memory: so whoever goes over
/// a page has one of them read at a time.
pub struct GenerationText(GenerationRow);

impl GenerationText {
    pub fn id(&self) -> &str {
        &self.0.id
    }

    pub fn read(self) -> Generation {
        generation_from_row(self.0)
    }
}

/// The attempts of webhook deliveries (`d`), and the delivery each is of (`o`).
const DELIVERIES: &str = "FROM webhook_deliveries d LEFT JOIN webhook_outbox o ON o.id = d.delivery_id";

/// Those columns of one that are small.
const DELIVERY_COLS: &str = "d.id, d.key_id, d.generation_id, d.attempt_number, d.status_code, d.success, d.created_at, d.delivery_id";

/// An outbox delivery's attempts keep no copy of its payload: each shows the
/// delivery's, its latest attempt's (migration 029).
const DELIVERY_PAYLOAD: &str = "CASE WHEN d.payload_json = '' AND o.payload_json IS NOT NULL THEN o.payload_json ELSE d.payload_json END";

/// How far back the latency percentiles look, and at how many requests: the
/// newest of that time.
const PERCENTILE_MINUTES: i64 = 60;
const PERCENTILE_SAMPLE: i64 = 10_000;

/// How many models the stats name, the most used first.
const MODELS_NAMED: usize = 20;

/// `t` as SQLite's `datetime('now')` writes a time, so the two compare as text.
fn sqlite_time(t: DateTime<Utc>) -> String {
    t.format("%Y-%m-%d %H:%M:%S").to_string()
}

fn pg_time(t: DateTime<Utc>) -> DateTime<Utc> {
    t
}

/// The JSON path to one `metadata` key, for SQLite. A key is letters, digits,
/// `_`, `.` and `-` (`validator::is_metadata_key`), so quoting it is enough to
/// read a dotted one as a single key.
fn metadata_path(key: &str) -> String {
    format!("$.\"{key}\"")
}

/// The request log's rows of one model at one provider, added up, or what
/// stays of deleted applications' (`db::sums`).
#[derive(sqlx::FromRow)]
struct UsageRow {
    model: String,
    provider: String,
    requests: i64,
    completed: i64,
    failed: i64,
    cost_usd: f64,
    latency_ms: f64,
}

/// The stats of `rows`: in all, by model and by provider.
fn stats_of(rows: Vec<UsageRow>, last_minute: i64, latency_percentiles: LatencyPercentiles, since: DateTime<Utc>) -> ProxyStats {
    /// Requests, failures, cost and latency, summed.
    #[derive(Default, Clone, Copy)]
    struct Sum(i64, i64, f64, f64);
    impl Sum {
        fn add(&mut self, r: &UsageRow) {
            *self = Sum(self.0 + r.requests, self.1 + r.failed, self.2 + r.cost_usd, self.3 + r.latency_ms);
        }
        fn mean_latency(&self) -> f64 {
            if self.0 > 0 {
                self.3 / self.0 as f64
            } else {
                0.0
            }
        }
    }
    let mut all = Sum::default();
    let (mut models, mut providers) = (std::collections::BTreeMap::<&str, Sum>::new(), std::collections::BTreeMap::<&str, Sum>::new());
    for r in &rows {
        all.add(r);
        models.entry(&r.model).or_default().add(r);
        providers.entry(&r.provider).or_default().add(r);
    }
    let most_used = |by: std::collections::BTreeMap<&str, Sum>| {
        let mut by: Vec<(String, Sum)> = by.into_iter().map(|(name, sum)| (name.to_string(), sum)).collect();
        by.sort_by_key(|(_, sum)| std::cmp::Reverse(sum.0));
        by
    };
    ProxyStats {
        since,
        total_requests: all.0 as u64,
        successful_requests: rows.iter().map(|r| r.completed).sum::<i64>() as u64,
        failed_requests: all.1 as u64,
        total_cost_usd: all.2,
        avg_latency_ms: all.mean_latency(),
        requests_per_minute: last_minute as f64,
        models_used: most_used(models)
            .into_iter()
            .take(MODELS_NAMED)
            .map(|(model, sum)| ModelUsageStat { model, requests: sum.0 as u64, cost_usd: sum.2, avg_latency_ms: sum.mean_latency() })
            .collect(),
        providers_used: most_used(providers)
            .into_iter()
            .map(|(provider, sum)| ProviderUsageStat {
                provider,
                requests: sum.0 as u64,
                failures: sum.1 as u64,
                cost_usd: sum.2,
                avg_latency_ms: sum.mean_latency(),
            })
            .collect(),
        latency_percentiles,
    }
}

/// Only what `user_id` made: signed in, or with an API key they own. The one
/// rule for what a person who may read only their own sees. Generations and
/// requests both name the person and the key.
macro_rules! push_made_by {
    ($q:expr, $user_id:expr) => {
        $q.push("(user_id = ").push_bind($user_id.to_string());
        $q.push(" OR key_id IN (SELECT id FROM api_keys WHERE owner_user_id = ").push_bind($user_id.to_string()).push("))");
    };
}

/// Only the rows of `$table` whose request carries `$tag`: what a request made has its id.
macro_rules! push_tagged {
    ($q:expr, $few:expr, $table:literal, $tag:expr) => {
        $q.push(if $few {
            " AND id IN (SELECT t.request_id FROM request_log_tags t WHERE "
        } else {
            concat!(" AND EXISTS (SELECT 1 FROM request_log_tags t WHERE t.request_id = ", $table, ".id AND ")
        });
        $q.push("t.tag = ").push_bind($tag.to_string()).push(")");
    };
}

/// One page, newest first.
macro_rules! push_page {
    ($q:expr, $db:ty, $page:expr, $per_page:expr) => {
        $q.push(" ORDER BY created_at DESC, ")
            .push(<$db>::IN_TURN)
            .push(" DESC LIMIT ")
            .push_bind(i64::from($per_page))
            .push(" OFFSET ")
            .push_bind(crate::api::pagination::offset($page, $per_page) as i64);
    };
}

/// The audit entries filed under an org, or under none, that `$filter` leaves.
macro_rules! push_entries_of {
    ($q:expr, $org:expr, $filter:expr, $time:path) => {
        let filter = $filter;
        $q.push(" FROM audit_log WHERE org_id ");
        match $org {
            AuditLogOrg::Org(o) => $q.push("= ").push_bind(o.to_string()),
            AuditLogOrg::NoOrg => $q.push("IS NULL"),
        };
        if let Some(id) = filter.id {
            $q.push(" AND id = ").push_bind(id.to_string());
        }
        if let Some(a) = filter.actor_key_id {
            $q.push(" AND actor_key_id = ").push_bind(a.to_string());
        }
        if let Some(a) = filter.actor {
            $q.push(" AND (LOWER(actor_label) = LOWER(")
                .push_bind(a.to_string())
                .push(") OR actor_key_id = LOWER(")
                .push_bind(a.to_string())
                .push(") OR actor_user_id = ")
                .push_bind(a.to_string());
            // An entry of an earlier litegen names a person by their address alone.
            $q.push(" OR (actor_user_id IS NULL AND LOWER(actor_label) = (SELECT LOWER(email) FROM users WHERE id = ").push_bind(a.to_string()).push(")))");
        }
        if let Some(a) = filter.action {
            $q.push(" AND action = ").push_bind(a.to_string());
        }
        if let Some(t) = filter.target_id {
            $q.push(" AND target_id = ").push_bind(t.to_string());
        }
        if let Some(t) = filter.from {
            $q.push(" AND created_at >= ").push_bind($time(t));
        }
        if let Some(t) = filter.to {
            $q.push(" AND created_at <= ").push_bind($time(t));
        }
    };
}

/// A batch of an export: the rows that `$rows` pushes the `FROM` and `WHERE`
/// of, in the order of a page, from `$from` on, the `$way` that is short. They
/// are read one at a time, and no more of them than make a batch.
macro_rules! read_batch {
    ($self:ident, $db:ty, $columns:expr, $rows:expr, $way:expr, $from:expr, $most:expr, $row:ty, $made:path, $text:expr, at: $at:literal, $moment:literal, $number:literal) => {{
        let (most, number) = ($most.min(EXPORT_BATCH_ROWS), <$db>::IN_TURN);
        let mut q = QueryBuilder::<$db>::new(format!("SELECT {}, {} AS read_at, CAST({number} AS TEXT) AS in_turn", $columns, $at));
        // In one statement with the rows, so nothing is written in between.
        if let ExportFrom::Offset(_) = $from {
            q.push(", (SELECT COUNT(*)");
            $rows(&mut q, Way::FromTheFew);
            q.push(") AS total");
        }
        $rows(&mut q, $way);
        if let ExportFrom::After(last) = $from {
            q.push(format!(" AND (created_at, {number}) < (CAST("))
                .push_bind(last.at.clone())
                .push(concat!(" AS ", $moment, "), CAST("))
                .push_bind(last.in_turn.clone())
                .push(concat!(" AS ", $number, "))"));
        }
        q.push(format!(" ORDER BY created_at DESC, {number} DESC LIMIT ")).push_bind(i64::from(most));
        if let ExportFrom::Offset(rows) = $from {
            q.push(" OFFSET ").push_bind(i64::try_from(*rows).unwrap_or(i64::MAX));
        }
        let (mut batch, mut bytes) = (ExportBatch::default(), 0);
        let mut found = q.build().persistent(false).fetch($self.pool());
        while let Some(row) = found.try_next().await? {
            if let ExportFrom::Offset(_) = $from {
                batch.total = row.try_get::<i64, _>("total")? as u64;
            }
            batch.last = Some(RowAfter { at: row.try_get("read_at")?, in_turn: row.try_get("in_turn")? });
            let row = <$row>::from_row(&row)?;
            bytes += $text(&row);
            batch.rows.push($made(row));
            if bytes >= EXPORT_BATCH_BYTES {
                return Ok(batch);
            }
        }
        drop(found);
        if batch.rows.len() < most as usize {
            batch.last = None;
        }
        if let (ExportFrom::Offset(1..), true) = ($from, batch.rows.is_empty()) {
            let mut q = QueryBuilder::<$db>::new("SELECT COUNT(*)");
            $rows(&mut q, Way::FromTheFew);
            let (total,): (i64,) = q.build_query_as().persistent(false).fetch_one($self.pool()).await?;
            batch.total = total as u64;
        }
        Ok(batch)
    }};
}

macro_rules! lists {
    // `time`: a time as the database compares it. `metadata`: the text of a
    // `metadata` key, as SQL before and after the key's own value. `parts`: a
    // page of generations, as SQL before and after its own `SELECT`, with the
    // two parts of a large `metadata` ([`listed_generation`]). `tags`: a logged
    // request's tags in one text. `at`: a row's `created_at` as text, exactly,
    // the type that text is read back as, and the one of [`Dialect::IN_TURN`].
    ($store:ty, $db:ty, time: $time:path, metadata: $open:literal, $key:path, $close:literal, parts: $parts:literal, $of:literal, tags: $tags:literal, at: $at:literal, $moment:literal, $number:literal) => {
        impl $store {
            /// `select` of the generations that an org's (an app's) list has under `filter`.
            fn generations_of(select: &str, org_id: &str, app_id: Option<&str>, filter: &GenerationFilter<'_>, way: Way) -> QueryBuilder<'static, $db> {
                let few = way == Way::FromTheFew && (filter.end_user.is_some() || filter.tag.is_some());
                let and = <$db>::and(few);
                let mut q = QueryBuilder::<$db>::new(format!("{select} FROM generations WHERE TRUE"));
                q.push(and).push("org_id = ").push_bind(org_id.to_string());
                if let Some(app) = app_id { q.push(and).push("app_id = ").push_bind(app.to_string()); }
                if let Some(user) = filter.made_by {
                    q.push(" AND ");
                    push_made_by!(q, user);
                }
                if let Some(s) = filter.status { q.push(and).push("status = ").push_bind(s.to_string()); }
                if let Some(m) = filter.media_type { q.push(and).push("media_type = ").push_bind(m.to_string()); }
                if let Some(m) = filter.model { q.push(and).push("model = ").push_bind(m.to_string()); }
                if let Some(k) = filter.key_id { q.push(and).push("key_id = ").push_bind(k.to_string()); }
                if let Some(u) = filter.user_id { q.push(and).push("user_id = ").push_bind(u.to_string()); }
                if let Some(e) = filter.end_user {
                    q.push(if few { " AND id IN (SELECT l.id FROM request_logs l WHERE " } else { " AND EXISTS (SELECT 1 FROM request_logs l WHERE l.id = generations.id AND " });
                    q.push("l.org_id = ").push_bind(org_id.to_string()).push(" AND l.end_user = ").push_bind(e.to_string()).push(")");
                }
                if let Some(t) = filter.tag { push_tagged!(q, few, "generations", t); }
                if let Some(t) = filter.from { q.push(and).push("created_at >= ").push_bind($time(t)); }
                if let Some(t) = filter.to { q.push(and).push("created_at <= ").push_bind($time(t)); }
                q
            }

            /// The rows of the request log that an org's (an app's) list has under `filter`.
            fn push_logs_of(q: &mut QueryBuilder<'_, $db>, org_id: &str, app_id: Option<&str>, filter: &RequestLogFilter<'_>, way: Way) {
                let few = way == Way::FromTheFew && filter.tag.is_some();
                let and = <$db>::and(few);
                q.push(" FROM request_logs WHERE TRUE").push(and).push("org_id = ").push_bind(org_id.to_string());
                if let Some(app) = app_id { q.push(and).push("app_id = ").push_bind(app.to_string()); }
                if let Some(id) = filter.id { q.push(" AND id = ").push_bind(id.to_string()); }
                if let Some(user) = filter.made_by {
                    q.push(" AND ");
                    push_made_by!(q, user);
                }
                if let Some(m) = filter.model { q.push(and).push("model = ").push_bind(m.to_string()); }
                if let Some(p) = filter.provider { q.push(and).push("provider = ").push_bind(p.to_string()); }
                if let Some(s) = filter.status { q.push(and).push("status = ").push_bind(s.to_string()); }
                if let Some(m) = filter.media_type { q.push(and).push("media_type = ").push_bind(m.to_string()); }
                if let Some(k) = filter.key_id { q.push(and).push("key_id = ").push_bind(k.to_string()); }
                if let Some(u) = filter.user_id { q.push(and).push("user_id = ").push_bind(u.to_string()); }
                if let Some(e) = filter.end_user { q.push(and).push("end_user = ").push_bind(e.to_string()); }
                if let Some(t) = filter.tag { push_tagged!(q, few, "request_logs", t); }
                if let Some(t) = filter.from { q.push(and).push("created_at >= ").push_bind($time(t)); }
                if let Some(t) = filter.to { q.push(and).push("created_at <= ").push_bind($time(t)); }
                for (k, v) in filter.metadata {
                    q.push($open).push_bind($key(k)).push($close).push_bind(v.clone());
                }
            }

            /// [`super::GenerationStore::list_generations_page`].
            pub(super) async fn generations_page(
                &self,
                org_id: &str,
                app_id: Option<&str>,
                filter: &GenerationFilter<'_>,
                page: u32,
                per_page: u32,
            ) -> Result<(Vec<GenerationText>, u64), sqlx::Error> {
                let narrowed = |select: &str, way| Self::generations_of(select, org_id, app_id, filter, way);
                let (total,): (i64,) = narrowed("SELECT COUNT(*)", Way::FromTheFew).build_query_as().persistent(false).fetch_one(self.pool()).await?;
                // The page first, by its ids and times, and then what of each row is large.
                let page_of = format!("SELECT {} FROM ({}SELECT {GENERATION_COLS}, {} AS in_turn", listed_generation(), $parts, <$db>::IN_TURN);
                let mut q = narrowed(&page_of, Way::to_a_page_of(total));
                push_page!(q, $db, page, per_page);
                q.push($of).push(") AS listed ORDER BY created_at DESC, in_turn DESC");
                let rows: Vec<GenerationRow> = page_rows(q.build_query_as().persistent(false).fetch(self.pool()), MOST_OF_A_PAGE).await?;
                Ok((rows.into_iter().map(GenerationText).collect(), total as u64))
            }

            /// [`super::GenerationStore::listed_generations`].
            pub(super) async fn generations_named(&self, ids: &[String]) -> Result<Vec<GenerationText>, sqlx::Error> {
                if ids.is_empty() {
                    return Ok(Vec::new());
                }
                let mut q = QueryBuilder::<$db>::new(format!("SELECT {} FROM ({}SELECT {GENERATION_COLS} FROM generations WHERE id IN (", listed_generation(), $parts));
                let mut named = q.separated(", ");
                for id in ids {
                    named.push_bind(id.clone());
                }
                named.push_unseparated(")");
                q.push($of).push(") AS listed");
                let rows: Vec<GenerationRow> = q.build_query_as().fetch_all(self.pool()).await?;
                Ok(rows.into_iter().map(GenerationText).collect())
            }

            /// [`super::GenerationStore::generation_made_by`].
            pub(super) async fn generation_is_by(&self, id: &str, user_id: &str) -> Result<bool, sqlx::Error> {
                let mut q = QueryBuilder::<$db>::new("SELECT 1 FROM generations WHERE id = ");
                q.push_bind(id.to_string()).push(" AND ");
                push_made_by!(q, user_id);
                Ok(q.build().fetch_optional(self.pool()).await?.is_some())
            }

            /// [`RequestLogStore::get_request_logs_for_tenant_filtered`](super::RequestLogStore::get_request_logs_for_tenant_filtered).
            pub(super) async fn request_logs_page(
                &self,
                org_id: &str,
                app_id: Option<&str>,
                filter: &RequestLogFilter<'_>,
                page: u32,
                per_page: u32,
            ) -> Result<(Vec<RequestLog>, u64), sqlx::Error> {
                let narrowed = |select: &str, way| {
                    let mut q = QueryBuilder::<$db>::new(format!("SELECT {select}"));
                    Self::push_logs_of(&mut q, org_id, app_id, filter, way);
                    q
                };
                let (total,): (i64,) = narrowed("COUNT(*)", Way::FromTheFew).build_query_as().persistent(false).fetch_one(self.pool()).await?;
                // One by its id is whole.
                let (columns, most) = if filter.id.is_some() { (REQUEST_LOG_COLS.to_string(), usize::MAX) } else { (listed(&LISTED_REQUEST_LOG), MOST_OF_A_PAGE) };
                let mut q = narrowed(&format!("{columns}, {}", $tags), Way::to_a_page_of(total));
                push_page!(q, $db, page, per_page);
                let rows: Vec<RequestLogRow> = page_rows(q.build_query_as().persistent(false).fetch(self.pool()), most).await?;
                Ok((rows.into_iter().map(request_log_from_row).collect(), total as u64))
            }

            /// [`RequestLogStore::export_request_logs`](super::RequestLogStore::export_request_logs).
            pub(super) async fn request_logs_batch(
                &self,
                org_id: &str,
                app_id: Option<&str>,
                filter: &RequestLogFilter<'_>,
                from: &ExportFrom,
                most: u32,
            ) -> Result<ExportBatch<RequestLog>, sqlx::Error> {
                // Of a tag that few carry, a batch is read from those, as a page of them is: back in time it would look at the
                // whole log for them. No more are counted than it takes to tell.
                let way = match filter.tag {
                    Some(tag) => {
                        let carry = "SELECT COUNT(*) FROM (SELECT 1 FROM request_log_tags WHERE tag = $1 LIMIT $2) AS carry";
                        Way::to_a_page_of(sqlx::query_scalar(carry).bind(tag).bind(Way::MANY).persistent(false).fetch_one(self.pool()).await?)
                    }
                    None => Way::BackInTime,
                };
                let rows = |q: &mut QueryBuilder<'_, $db>, way| Self::push_logs_of(q, org_id, app_id, filter, way);
                let text = |r: &RequestLogRow| r.model.len() + [&r.error, &r.metadata].into_iter().flatten().map(String::len).sum::<usize>();
                read_batch!(self, $db, format!("{}, {}", listed(&LISTED_REQUEST_LOG), $tags), rows, way, from, most, RequestLogRow, request_log_from_row, text, at: $at, $moment, $number)
            }

            /// [`ApiKeyStore::list_api_keys_for_app`](super::ApiKeyStore::list_api_keys_for_app).
            pub(super) async fn api_keys_page(&self, app_id: &str, filter: &ApiKeyFilter<'_>, page: u32, per_page: u32) -> Result<(Vec<ListedApiKey>, u64), sqlx::Error> {
                let now = Utc::now();
                let narrowed = |select: &str| {
                    let mut q = QueryBuilder::<$db>::new(format!("SELECT {select} FROM api_keys WHERE app_id = "));
                    q.push_bind(app_id.to_string());
                    if let Some(owner) = filter.owner { q.push(" AND owner_user_id = ").push_bind(owner.to_string()); }
                    if let Some(text) = filter.q {
                        let mut or = " AND (";
                        for column in ["name", "public_id", "key_prefix"] {
                            q.push(or).push(<$db>::WITHIN).push("(LOWER(").push(column).push("), LOWER(").push_bind(text.to_string()).push(")) > 0");
                            or = " OR ";
                        }
                        q.push(")");
                    }
                    // As `ApiKey::status` tells it.
                    if let Some(status) = filter.status {
                        q.push(match status {
                            KeyStatus::Revoked => " AND revoked_at IS NOT NULL",
                            KeyStatus::Blocked => " AND revoked_at IS NULL AND NOT is_active",
                            KeyStatus::Expired | KeyStatus::Active => " AND revoked_at IS NULL AND is_active",
                        });
                        match status {
                            KeyStatus::Expired => { q.push(" AND expires_at < ").push_bind(now); }
                            KeyStatus::Active => { q.push(" AND (expires_at IS NULL OR expires_at >= ").push_bind(now).push(")"); }
                            KeyStatus::Blocked | KeyStatus::Revoked => {}
                        }
                    }
                    q
                };
                let mut q = narrowed(&listed(&LISTED_API_KEY));
                push_page!(q, $db, page, per_page);
                let rows: Vec<ApiKeyRow> = q.build_query_as().persistent(false).fetch_all(self.pool()).await?;
                // The first page is mostly all there are.
                let total = if page <= 1 && rows.len() < per_page as usize {
                    rows.len() as i64
                } else {
                    narrowed("COUNT(*)").build_query_as::<(i64,)>().persistent(false).fetch_one(self.pool()).await?.0
                };
                Ok((rows.into_iter().map(listed_api_key).collect(), total as u64))
            }

            /// [`OrgStore::names_of`](super::OrgStore::names_of).
            pub(super) async fn named(&self, what: Named, ids: &[String], within: Option<&str>) -> Result<Vec<NameOf>, sqlx::Error> {
                // The id, the name, whose it is, the table, and what makes a row the org's.
                let (id, name, owner, table, org, close) = match what {
                    Named::Key => ("id", "name", "owner_user_id", "api_keys", "org_id = ", ""),
                    Named::Person => ("id", "email", "NULL", "users", "id IN (SELECT user_id FROM organization_members WHERE org_id = ", ")"),
                    Named::App => ("id", "name", "NULL", "applications", "org_id = ", ""),
                    Named::Org => ("id", "name", "NULL", "organizations", "id = ", ""),
                    Named::EndUser => ("end_user_id", "alias", "NULL", "end_users", "org_id = ", ""),
                };
                let mut found = Vec::new();
                for ids in ids.chunks(NAMES_AT_ONCE) {
                    let mut q = QueryBuilder::<$db>::new(format!("SELECT {id} AS id, substr({name}, 1, 256) AS name, CAST({owner} AS TEXT) AS owner FROM {table} WHERE {name} IS NOT NULL AND {id} IN ("));
                    let mut asked = q.separated(", ");
                    for id in ids {
                        asked.push_bind(id.clone());
                    }
                    asked.push_unseparated(")");
                    if let Some(within) = within {
                        q.push(" AND ").push(org).push_bind(within.to_string()).push(close);
                    }
                    found.extend(q.build_query_as::<NameOf>().fetch_all(self.pool()).await?);
                }
                Ok(found)
            }

            /// [`RequestLogStore::request_made_by`](super::RequestLogStore::request_made_by).
            pub(super) async fn request_is_by(&self, id: &str, user_id: &str) -> Result<bool, sqlx::Error> {
                let mut q = QueryBuilder::<$db>::new("SELECT 1 FROM request_logs WHERE id = ");
                q.push_bind(id.to_string()).push(" AND ");
                push_made_by!(q, user_id);
                Ok(q.build().fetch_optional(self.pool()).await?.is_some())
            }

            /// [`StatsStore::recent_requests`](super::StatsStore::recent_requests).
            pub(super) async fn requests_since(&self, minutes: u32) -> Result<Vec<RecentOf>, sqlx::Error> {
                let since = self.clock_now().await? - chrono::Duration::minutes(i64::from(minutes));
                let mut q = QueryBuilder::<$db>::new(
                    "SELECT provider, media_type, COUNT(*) AS requests, SUM(CASE WHEN status = 'failed' THEN 1 ELSE 0 END) AS failed \
                     FROM request_logs WHERE NOT cache_hit AND created_at >= ",
                );
                q.push_bind($time(since)).push(" GROUP BY provider, media_type");
                q.build_query_as().persistent(false).fetch_all(self.pool()).await
            }

            /// [`StatsStore::get_stats_for_tenant`](super::StatsStore::get_stats_for_tenant).
            pub(super) async fn stats_since(
                &self,
                org_id: &str,
                app_id: Option<&str>,
                made_by: Option<&str>,
                metadata: &[(String, String)],
                days: u32,
            ) -> Result<ProxyStats, sqlx::Error> {
                let now = self.clock_now().await?;
                let since = now - chrono::Duration::days(i64::from(days));
                let narrowed = |select: &str, since: DateTime<Utc>| {
                    let mut q = QueryBuilder::<$db>::new(format!("SELECT {select} FROM request_logs WHERE org_id = "));
                    q.push_bind(org_id.to_string());
                    if let Some(app) = app_id { q.push(" AND app_id = ").push_bind(app.to_string()); }
                    if let Some(user) = made_by {
                        q.push(" AND ");
                        push_made_by!(q, user);
                    }
                    q.push(" AND created_at >= ").push_bind($time(since));
                    for (k, v) in metadata {
                        q.push($open).push_bind($key(k)).push($close).push_bind(v.clone());
                    }
                    q
                };
                let mut q = narrowed(
                    "model, provider, COUNT(*) AS requests, \
                     SUM(CASE WHEN status = 'completed' THEN 1 ELSE 0 END) AS completed, \
                     SUM(CASE WHEN status = 'failed' THEN 1 ELSE 0 END) AS failed, \
                     CAST(SUM(cost_usd) AS DOUBLE PRECISION) AS cost_usd, \
                     CAST(SUM(latency_ms) AS DOUBLE PRECISION) AS latency_ms",
                    since,
                );
                q.push(" GROUP BY model, provider");
                if app_id.is_none() && made_by.is_none() && metadata.is_empty() {
                    let (first_day, _) = super::sums::days(Some(since), None);
                    q.push(
                        " UNION ALL SELECT model, provider, CAST(SUM(requests) AS BIGINT), \
                         CAST(SUM(CASE WHEN status = 'completed' THEN requests ELSE 0 END) AS BIGINT), \
                         CAST(SUM(CASE WHEN status = 'failed' THEN requests ELSE 0 END) AS BIGINT), \
                         SUM(cost_usd), CAST(SUM(latency_ms) AS DOUBLE PRECISION) \
                         FROM request_log_sums WHERE org_id = ",
                    );
                    q.push_bind(org_id.to_string()).push(" AND day >= ").push_bind(first_day).push(" GROUP BY model, provider");
                }
                let rows: Vec<UsageRow> = q.build_query_as().persistent(false).fetch_all(self.pool()).await?;
                let (last_minute,): (i64,) =
                    narrowed("COUNT(*)", now - chrono::Duration::minutes(1)).build_query_as().persistent(false).fetch_one(self.pool()).await?;
                let mut q = narrowed("latency_ms", now - chrono::Duration::minutes(PERCENTILE_MINUTES));
                q.push(" AND status = 'completed' ORDER BY created_at DESC, id DESC LIMIT ").push_bind(PERCENTILE_SAMPLE);
                let mut latencies: Vec<(i64,)> = q.build_query_as().persistent(false).fetch_all(self.pool()).await?;
                latencies.sort_unstable();
                Ok(stats_of(rows, last_minute, compute_percentiles(latencies, PERCENTILE_MINUTES), since))
            }

            /// [`AuditStore::list_audit_log_for_tenant_filtered`](super::AuditStore::list_audit_log_for_tenant_filtered).
            pub(super) async fn audit_log_page(
                &self,
                org: AuditLogOrg<'_>,
                filter: &TenantAuditFilter<'_>,
                page: u32,
                per_page: u32,
            ) -> Result<(Vec<AuditLogEntry>, u64), sqlx::Error> {
                let narrowed = |select: &str| {
                    let mut q = QueryBuilder::<$db>::new(format!("SELECT {select}"));
                    push_entries_of!(q, org, filter, $time);
                    q
                };
                let (total,): (i64,) = narrowed("COUNT(*)").build_query_as().persistent(false).fetch_one(self.pool()).await?;
                // One by its id is whole.
                let (columns, most) = if filter.id.is_some() { (AUDIT_LOG_COLS.to_string(), usize::MAX) } else { (listed(&LISTED_AUDIT_LOG), MOST_OF_A_PAGE) };
                let mut q = narrowed(&columns);
                push_page!(q, $db, page, per_page);
                let rows: Vec<AuditLogRow> = page_rows(q.build_query_as().persistent(false).fetch(self.pool()), most).await?;
                Ok((rows.into_iter().map(audit_log_from_row).collect(), total as u64))
            }

            /// [`AuditStore::export_audit_log`](super::AuditStore::export_audit_log).
            pub(super) async fn audit_log_batch(
                &self,
                org: AuditLogOrg<'_>,
                filter: &TenantAuditFilter<'_>,
                from: &ExportFrom,
                most: u32,
            ) -> Result<ExportBatch<AuditLogEntry>, sqlx::Error> {
                let rows = |q: &mut QueryBuilder<'_, $db>, _: Way| {
                    push_entries_of!(q, org, filter, $time);
                };
                let text = |r: &AuditLogRow| r.actor_label.len() + r.target_id.len() + [&r.before_json, &r.after_json].into_iter().flatten().map(String::len).sum::<usize>();
                read_batch!(self, $db, listed(&LISTED_AUDIT_LOG), rows, Way::BackInTime, from, most, AuditLogRow, audit_log_from_row, text, at: $at, $moment, $number)
            }

            /// [`WebhookStore::webhook_delivery`](super::WebhookStore::webhook_delivery).
            pub(super) async fn webhook_delivery_by_itself(&self, key_id: &str, id: &str) -> Result<Option<WebhookDelivery>, sqlx::Error> {
                let sql = format!("SELECT {DELIVERY_COLS}, d.url, d.response_body, d.error_message, {DELIVERY_PAYLOAD} AS payload_json {DELIVERIES} WHERE d.key_id = $1 AND d.id = $2");
                let row: Option<WebhookDeliveryRow> = sqlx::query_as(&sql).bind(key_id).bind(id).fetch_optional(self.pool()).await?;
                Ok(row.map(webhook_delivery_from_row))
            }

            /// [`WebhookStore::list_webhook_deliveries`](super::WebhookStore::list_webhook_deliveries).
            pub(super) async fn webhook_deliveries_page(&self, key_id: &str, page: u32, per_page: u32) -> Result<(Vec<WebhookDelivery>, i64), sqlx::Error> {
                let (total,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM webhook_deliveries WHERE key_id = $1").bind(key_id).persistent(false).fetch_one(self.pool()).await?;
                let columns = listed(&[
                    Col::As(DELIVERY_COLS),
                    Col::url("d.url"),
                    Col::Text("response_body", "d.response_body", MOST_LISTED),
                    Col::Text("error_message", "d.error_message", MOST_LISTED),
                    Col::Text("payload_json", DELIVERY_PAYLOAD, MOST_LISTED),
                ]);
                let mut q = QueryBuilder::<$db>::new(format!("SELECT {columns} {DELIVERIES} WHERE d.key_id = "));
                q.push_bind(key_id.to_string()).push(" ORDER BY d.created_at DESC, d.attempt_number DESC, d.").push(<$db>::IN_TURN).push(" DESC LIMIT ").push_bind(i64::from(per_page));
                q.push(" OFFSET ").push_bind(crate::api::pagination::offset(page, per_page) as i64);
                let rows: Vec<WebhookDeliveryRow> = page_rows(q.build_query_as().persistent(false).fetch(self.pool()), MOST_OF_A_PAGE).await?;
                Ok((rows.into_iter().map(webhook_delivery_from_row).collect(), total))
            }
        }
    };
}

// The databases read only a `metadata` that is large, and Postgres reads it once.
lists!(
    SqliteDatabase,
    sqlx::Sqlite,
    time: sqlite_time,
    metadata: " AND json_extract(metadata, ",
    metadata_path,
    ") = ",
    parts: "SELECT page.*, \
                CASE WHEN octet_length(metadata) > 16384 AND json_valid(metadata) THEN json_remove(metadata, '$.request') END AS rest, \
                CASE WHEN octet_length(metadata) > 16384 AND json_valid(metadata) THEN octet_length(metadata -> '$.request') END AS request_bytes \
            FROM (",
    ") AS page",
    tags: "(SELECT group_concat(t.tag, ',') FROM request_log_tags t WHERE t.request_id = request_logs.id) AS tags",
    at: "CAST(created_at AS TEXT)",
    "TEXT",
    "INTEGER"
);
// `jsonb` refuses the escape of U+0000, and would fail the whole read for one
// row that holds it. Such a row matches no filter.
lists!(
    PostgresDatabase,
    sqlx::Postgres,
    time: pg_time,
    metadata: " AND CASE WHEN strpos(metadata, '\\u0000') > 0 THEN NULL ELSE metadata::jsonb ->> ",
    str::to_string,
    " END = ",
    parts: "SELECT page.*, (parsed.doc - 'request')::text AS rest, octet_length((parsed.doc -> 'request')::text) AS request_bytes FROM (",
    ") AS page CROSS JOIN LATERAL (SELECT CASE WHEN octet_length(page.metadata) > 16384 AND strpos(page.metadata, '\\u0000') = 0 \
        THEN page.metadata::jsonb END AS doc OFFSET 0) AS parsed",
    tags: "(SELECT string_agg(t.tag, ',') FROM request_log_tags t WHERE t.request_id = request_logs.id) AS tags",
    at: "to_char(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"')",
    "timestamptz",
    "TEXT"
);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::prelude::*;
    use crate::db::LoggedRequest;
    use crate::management::types::Attribution;

    /// The steps SQLite takes for `asked`, which begins with `EXPLAIN QUERY PLAN`.
    async fn steps(db: &SqliteDatabase, mut asked: QueryBuilder<'_, sqlx::Sqlite>) -> String {
        let steps: Vec<(i64, i64, i64, String)> = asked.build_query_as().fetch_all(db.pool()).await.unwrap();
        steps.into_iter().map(|(.., step)| step).collect::<Vec<_>>().join(" | ")
    }

    const EXPLAIN: &str = "EXPLAIN QUERY PLAN SELECT COUNT(*)";

    /// Of a large table SQLite counts what a filter leaves from an index alone. It read every row of the org instead,
    /// prompt and all: half a second for 200,000.
    #[tokio::test]
    async fn generations_are_counted_from_an_index_alone() {
        let db = SqliteDatabase::connect("sqlite::memory:").await.unwrap();
        for filter in [
            GenerationFilter { status: Some("failed"), from: Some(Utc::now()), ..Default::default() },
            GenerationFilter { media_type: Some("video"), ..Default::default() },
            GenerationFilter { model: Some("m"), key_id: Some("k"), ..Default::default() },
            GenerationFilter { made_by: Some("u"), ..Default::default() },
            GenerationFilter { user_id: Some("u"), status: Some("failed"), ..Default::default() },
        ] {
            let steps = steps(&db, SqliteDatabase::generations_of(EXPLAIN, "o", Some("a"), &filter, Way::FromTheFew)).await;
            assert!(steps.starts_with("SEARCH generations USING COVERING INDEX idx_generations_tenant (org_id=? AND app_id=?"), "{filter:?}: {steps}");
        }
    }

    /// The few rows of a tag, or of an end user, are read and no others, whatever else narrows the list. Where they are
    /// many, a page goes back in time and looks at each row. Both ways lead to the same rows.
    #[tokio::test]
    async fn a_tag_and_an_end_user_lead_to_their_few_rows() {
        let db = SqliteDatabase::connect("sqlite::memory:").await.unwrap();
        let now = Some(Utc::now());
        let from_the_few = "sqlite_autoindex_";
        for (way, index) in [(Way::FromTheFew, from_the_few), (Way::BackInTime, "idx_")] {
            for filter in [
                RequestLogFilter { tag: Some("t"), ..Default::default() },
                RequestLogFilter { tag: Some("t"), model: Some("m"), status: Some("failed"), provider: Some("p"), from: now, ..Default::default() },
                RequestLogFilter { tag: Some("t"), key_id: Some("k"), end_user: Some("e"), ..Default::default() },
            ] {
                let mut asked = QueryBuilder::new(EXPLAIN);
                SqliteDatabase::push_logs_of(&mut asked, "o", Some("a"), &filter, way);
                let steps = steps(&db, asked).await;
                assert!(steps.starts_with(&format!("SEARCH request_logs USING INDEX {index}")), "{way:?}, {filter:?}: {steps}");
                assert!(way == Way::FromTheFew || steps.contains("(request_id=? AND tag=?)"), "each row's own tag: {steps}");
            }
            for (filter, own) in [
                (GenerationFilter { end_user: Some("e"), ..Default::default() }, "sqlite_autoindex_request_logs_1 (id=?)"),
                (
                    GenerationFilter { end_user: Some("e"), status: Some("completed"), key_id: Some("k"), from: now, ..Default::default() },
                    "sqlite_autoindex_request_logs_1 (id=?)",
                ),
                (GenerationFilter { tag: Some("t"), ..Default::default() }, "(request_id=? AND tag=?)"),
                (GenerationFilter { tag: Some("t"), user_id: Some("u"), model: Some("m"), from: now, ..Default::default() }, "(request_id=? AND tag=?)"),
            ] {
                let steps = steps(&db, SqliteDatabase::generations_of(EXPLAIN, "o", Some("a"), &filter, way)).await;
                assert!(steps.starts_with(&format!("SEARCH generations USING INDEX {index}")), "{way:?}, {filter:?}: {steps}");
                assert!(way == Way::FromTheFew || steps.contains(own), "each row's own request, or its tag: {steps}");
            }
        }

        let theirs = |end_user: &str, tag: &str| Attribution { end_user: Some(end_user.into()), tags: vec![tag.into(), "all".into()], ..Default::default() };
        for (id, whose) in [("a", theirs("e", "t")), ("b", theirs("e", "u")), ("c", theirs("f", "t"))] {
            db.log(&LoggedRequest {
                id,
                model: "m",
                provider: "p",
                status: "completed",
                media_type: "image",
                org_id: Some("o"),
                app_id: Some("a"),
                attributed: Some(&whose),
                ..Default::default()
            })
            .await
            .unwrap();
            sqlx::query(
                "INSERT INTO generations (id, model, provider, media_type, status, org_id, app_id) VALUES (?, 'm', 'p', 'image', 'completed', 'o', 'a')",
            )
            .bind(id)
            .execute(db.pool())
            .await
            .unwrap();
        }
        for way in [Way::FromTheFew, Way::BackInTime] {
            let mut asked = QueryBuilder::new("SELECT id");
            SqliteDatabase::push_logs_of(&mut asked, "o", Some("a"), &RequestLogFilter { tag: Some("t"), ..Default::default() }, way);
            let tagged: Vec<(String,)> = asked.push(" ORDER BY id").build_query_as().fetch_all(db.pool()).await.unwrap();
            assert_eq!(tagged, [("a".into(),), ("c".into(),)], "{way:?}");
            for (filter, theirs) in [
                (GenerationFilter { end_user: Some("e"), ..Default::default() }, ["a", "b"]),
                (GenerationFilter { tag: Some("t"), ..Default::default() }, ["a", "c"]),
            ] {
                let mut asked = SqliteDatabase::generations_of("SELECT id", "o", Some("a"), &filter, way);
                let made: Vec<(String,)> = asked.push(" ORDER BY id").build_query_as().fetch_all(db.pool()).await.unwrap();
                assert_eq!(made, theirs.map(|id| (id.to_string(),)), "{way:?}, {filter:?}");
            }
        }
    }

    /// Postgres reads what is asked either way.
    #[tokio::test]
    async fn postgres_reads_both_ways_against_postgres() {
        let Ok(url) = std::env::var("LITEGEN_PG_TEST_URL") else {
            eprintln!("skipping postgres_reads_both_ways_against_postgres: set LITEGEN_PG_TEST_URL");
            return;
        };
        let db = PostgresDatabase::connect(&url).await.expect("connect + migrate against the test Postgres");
        for way in [Way::FromTheFew, Way::BackInTime] {
            let filter = GenerationFilter {
                end_user: Some("e"),
                tag: Some("t"),
                user_id: Some("u"),
                status: Some("completed"),
                from: Some(Utc::now()),
                ..Default::default()
            };
            let mut asked = PostgresDatabase::generations_of("SELECT COUNT(*)", "nobody's", Some("a"), &filter, way);
            assert_eq!(asked.build_query_as::<(i64,)>().fetch_one(db.pool()).await.unwrap(), (0,));
            let mut asked = QueryBuilder::new("SELECT COUNT(*)");
            PostgresDatabase::push_logs_of(
                &mut asked,
                "nobody's",
                Some("a"),
                &RequestLogFilter { tag: Some("t"), model: Some("m"), ..Default::default() },
                way,
            );
            assert_eq!(asked.build_query_as::<(i64,)>().fetch_one(db.pool()).await.unwrap(), (0,));
        }
    }

    #[test]
    fn a_page_of_few_begins_with_them() {
        assert_eq!([0, 4_999, 5_000].map(Way::to_a_page_of), [Way::FromTheFew, Way::FromTheFew, Way::BackInTime]);
    }
}
