//! What a billed request may do, and what it holds while it runs. In two
//! steps, since its price may need the clip or the mesh it names:
//!
//! - [`admit`] checks everything that needs no price, before anything the
//!   request names is read. For every principal it is attributed to (key, org,
//!   app, org member, end user) it applies the principal's model allowlist
//!   ([`may_use`], which a quote asks too), brings its row up to now
//!   ([`load_current`]) and applies a budget already spent, its rpm limit and
//!   its parallel-request cap, whose slots are held from then on. This is also
//!   where a key whose quota is spent is refused, and nowhere else: it still
//!   reads, polls and cancels what it paid for. What the cache may answer for
//!   nothing is let past a spent budget here, and asked for its price below
//!   once the cache hasn't.
//! - [`Admitted::reserve`] then holds the price on the key's quota and on each
//!   principal's budget. Each hold is one atomic step under its cap, which is
//!   what caps spend: neither one large request nor a burst of them can pass.
//!   A refusal gives back the holds already taken.
//!
//! The [`LimitGuard`] that comes of it holds the parallel slots until it is
//! dropped and must be [`settle`](LimitGuard::settle)d with the actual cost.
//!
//! An org has two rows. Its own is its Owner's to set, and to raise. The other
//! (`EntityType::OrgCap`) is the gateway's operator's, and holds what the org
//! may cost the operator: its rate, its slots and its models hold for every
//! request, its budget only for what runs on the gateway's own vendor keys
//! ([`Keys`]). What runs on the org's own key costs the operator nothing, and
//! neither does an answer from the cache.
//!
//! Whoever has no limits of its own follows the gateway's default, where there
//! is one: an end user, and an org for the operator's row. Its row then holds
//! the spend and the window, and its budget is whatever the default is now
//! ([`in_force`]).

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::alerts::dollars;
use super::budget::{self, DefaultBudget};
use super::reservations::{self, Live, Reserved};
use super::store::{BudgetKind, ManagementStore};
use super::types::*;
use crate::api::errors::{error, retry_later};
use crate::api::middleware::rate_limit::{unverifiable_response, LimitRefusal};
use crate::api::middleware::{AppState, KeyContext, DEFAULT_ORG_ID};
use crate::config::Mode;
use crate::providers::Made;
use crate::proxy::router::{Dearest, Keys};

/// Header naming the end user a request is made on behalf of.
pub const END_USER_HEADER: &str = "x-litegen-end-user";
/// Header carrying comma-separated spend tags for a request.
pub const TAGS_HEADER: &str = "x-litegen-tags";

/// The most tags a request may send, and the longest one, in characters. The
/// `mcp` tag of a call made through MCP is litegen's own, and isn't counted.
const MAX_TAGS: usize = 20;
const MAX_TAG_LEN: usize = 64;
const MAX_END_USER_LEN: usize = 256;

/// Whether `id` may name an end user: 1 to 256 characters, of any alphabet.
pub fn is_end_user_id(id: &str) -> bool {
    (1..=MAX_END_USER_LEN).contains(&id.chars().count())
}

/// How exactly an end user's `last_seen_at` is kept. One who makes a request a
/// second costs no write for each.
const SEEN_AGAIN_AFTER: chrono::Duration = chrono::Duration::minutes(1);

/// The 400 for an id that can't name an end user.
pub const BAD_END_USER_ID: &str = "an end user's id is 1 to 256 characters";

/// End user and spend tags a caller attached to a request.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RequestAttribution {
    pub end_user: Option<String>,
    pub tags: Vec<String>,
}

/// A header that says whom a request is for, or how it is tagged, in a way
/// litegen can't use: the 400's code and message.
#[derive(Debug, Clone, PartialEq)]
pub struct BadAttribution {
    code: &'static str,
    message: String,
}

impl IntoResponse for BadAttribution {
    fn into_response(self) -> Response {
        error(StatusCode::BAD_REQUEST, self.code, &self.message)
    }
}

impl RequestAttribution {
    /// Whom the request is for and how it is tagged, by its headers, read as
    /// UTF-8. A header litegen can't use is refused, never left out or cut
    /// short: a request for an end user nobody could read would pass that end
    /// user's block and its budget, and its files would be nobody's.
    pub fn from_headers(headers: &HeaderMap) -> Result<Self, BadAttribution> {
        let text = |name: &str| headers.get(name).map(|v| std::str::from_utf8(v.as_bytes()).map(str::trim));
        let end_user = match text(END_USER_HEADER) {
            None | Some(Ok("")) => None,
            Some(Ok(id)) if is_end_user_id(id) => Some(id.to_string()),
            Some(_) => return Err(BadAttribution { code: "invalid_end_user", message: format!("{END_USER_HEADER}: {BAD_END_USER_ID}, in UTF-8") }),
        };
        let bad_tags = |why: String| BadAttribution { code: "invalid_tags", message: format!("{TAGS_HEADER}: {why}") };
        let mut tags: Vec<String> = match text(TAGS_HEADER) {
            None => Vec::new(),
            Some(Ok(list)) => list.split(',').map(str::trim).filter(|t| !t.is_empty()).map(str::to_string).collect(),
            Some(Err(_)) => return Err(bad_tags("must be UTF-8 text".into())),
        };
        tags.sort();
        tags.dedup();
        if let Some(long) = tags.iter().find(|t| t.chars().count() > MAX_TAG_LEN) {
            return Err(bad_tags(format!("a tag is at most {MAX_TAG_LEN} characters, and '{}…' is longer", long.chars().take(20).collect::<String>())));
        }
        let own = tags.iter().filter(|t| *t != crate::mcp::dispatch::MCP_TAG).count();
        if own > MAX_TAGS {
            return Err(bad_tags(format!("at most {MAX_TAGS} tags, not {own}")));
        }
        Ok(Self { end_user, tags })
    }
}

impl<S: Send + Sync> axum::extract::FromRequestParts<S> for RequestAttribution {
    type Rejection = BadAttribution;

    async fn from_request_parts(parts: &mut axum::http::request::Parts, _state: &S) -> Result<Self, Self::Rejection> {
        Self::from_headers(&parts.headers)
    }
}

/// The answer for a principal whose requests-per-minute bucket said no: the
/// 429 with `Retry-After`, or the fixed 503 when fail-closed could not check.
fn rate_refusal(entity: EntityType, rpm: u32, refusal: LimitRefusal) -> Response {
    let retry = match refusal {
        LimitRefusal::Exceeded { retry_after_secs } => retry_after_secs,
        LimitRefusal::Unverifiable => return unverifiable_response(),
    };
    let message = match entity {
        EntityType::OrgCap => format!("this organization has sent as many requests as the gateway takes from it, {rpm} a minute"),
        _ => format!("{} rate limit of {rpm} requests/minute exceeded", entity.as_str()),
    };
    retry_later(StatusCode::TOO_MANY_REQUESTS, "rate_limit_exceeded", &message, retry)
}

fn store_error(e: sqlx::Error) -> Response {
    if crate::db::is_away(&e) {
        return crate::api::errors::not_looked_up(&e);
    }
    tracing::error!(error = %e, "limits enforcement failed");
    retry_later(StatusCode::SERVICE_UNAVAILABLE, "service_unavailable", "temporarily unable to authorize request", 1)
}

// ─── Parallel-request slots ──────────────────────────────────────────────────

static IN_FLIGHT: LazyLock<Mutex<HashMap<(EntityType, String), u32>>> = LazyLock::new(Default::default);

/// One occupied parallel-request slot; freed on drop.
#[derive(Debug)]
pub struct ParallelSlot {
    key: (EntityType, String),
}

impl ParallelSlot {
    pub(crate) fn try_acquire(entity_type: EntityType, entity_id: &str, max: u32) -> Option<Self> {
        let key = (entity_type, entity_id.to_string());
        let mut map = IN_FLIGHT.lock().unwrap_or_else(|p| p.into_inner());
        let n = map.entry(key.clone()).or_insert(0);
        if *n >= max {
            return None;
        }
        *n += 1;
        Some(Self { key })
    }
}

impl Drop for ParallelSlot {
    fn drop(&mut self) {
        let mut map = IN_FLIGHT.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(n) = map.get_mut(&self.key) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                map.remove(&self.key);
            }
        }
    }
}

/// How many requests a principal currently has in flight.
pub fn in_flight(entity_type: EntityType, entity_id: &str) -> u32 {
    IN_FLIGHT.lock().unwrap_or_else(|p| p.into_inner()).get(&(entity_type, entity_id.to_string())).copied().unwrap_or(0)
}

// The slot machinery (`SlotGuard`, `SharedSlot`, `acquire_slot`) lives in `slots`;
// these re-exports keep the paths `enforce::SlotGuard` and `enforce::acquire_slot`.
pub use super::slots::{acquire_slot, SharedSlot, SlotGuard};

/// The answer for a principal whose parallel cap said no: a 429, or the fixed
/// 503 when fail-closed could not check. Nobody knows when one of the requests
/// in flight ends, so it says to look again in a second.
fn parallel_refusal(entity: EntityType, max: u32, refusal: LimitRefusal) -> Response {
    let message = match (refusal, entity) {
        (LimitRefusal::Unverifiable, _) => return unverifiable_response(),
        (_, EntityType::OrgCap) => format!("this organization has {max} requests in flight already, as many as the gateway takes from it at once"),
        _ => format!("{} has {max} requests in flight already", entity.as_str()),
    };
    retry_later(StatusCode::TOO_MANY_REQUESTS, "parallel_limit_exceeded", &message, 1)
}

/// Stable rate-limiter bucket id for a principal, disjoint from key ids.
fn bucket_id(entity_type: EntityType, entity_id: &str) -> uuid::Uuid {
    crate::util::uuid_of(&format!("limits:{}:{}", entity_type.as_str(), entity_id))
}

// ─── Model access ────────────────────────────────────────────────────────────

/// Whom a call by `ctx` counts against, and the member behind it: the
/// signed-in person, or the one who owns the key. The principals are its key,
/// its org, the org as the gateway's operator holds it, that member,
/// `end_user` when the call names one, and its app.
pub fn principals(ctx: Option<&KeyContext>, end_user: Option<&str>) -> (Option<String>, Vec<(EntityType, String)>) {
    let Some(ctx) = ctx else { return (None, Vec::new()) };
    let user_id = ctx.person().map(|(id, _)| id.to_string());
    let mut out: Vec<(EntityType, String)> = Vec::new();
    if let Some(k) = ctx.key_id {
        out.push((EntityType::Key, k.to_string()));
    }
    if let Some(o) = &ctx.org_id {
        out.push((EntityType::Org, o.clone()));
        out.push((EntityType::OrgCap, o.clone()));
        if let Some(u) = &user_id {
            out.push((EntityType::Member, member_entity_id(o, u)));
        }
        if let Some(eu) = end_user {
            out.push((EntityType::EndUser, end_user_entity_id(o, eu)));
        }
    }
    if let Some(a) = &ctx.app_id {
        out.push((EntityType::App, a.clone()));
    }
    (user_id, out)
}

/// Whom a request counts against, and the limits row each had as it was read.
#[derive(Debug, Default)]
pub struct HeldTo {
    /// The member it is billed to.
    user_id: Option<String>,
    rows: Vec<(EntityType, String, Option<EntityLimits>)>,
}

/// Refuse a request for `model_id` that its caller may not make: the org's
/// pool, the app's access, and the allowlist of everyone it counts against,
/// the gateway's operator's for the org included. It only reads, so a quote,
/// which names no end user, asks it as well as [`admit`]; that goes on with
/// what it read.
pub async fn may_use(state: &AppState, ctx: Option<&KeyContext>, end_user: Option<&str>, model_id: &str) -> Result<HeldTo, Response> {
    let not_allowed = |message: String| error(StatusCode::FORBIDDEN, "model_not_allowed", &message);
    let (org_id, app_id) = (ctx.and_then(|c| c.org_id.as_deref()), ctx.and_then(|c| c.app_id.as_deref()));
    let (pool, access) = state.db.models_allowed(org_id, app_id).await.map_err(store_error)?;
    if !pool.allows(model_id) || !access.allows(model_id) {
        return Err(not_allowed(format!("model '{model_id}' is not enabled for this organization or application")));
    }
    let Some(store) = state.db.management() else {
        // A store that keeps no limits: the request is only attributed.
        return Ok(HeldTo { user_id: ctx.and_then(|c| c.user.as_ref()).map(|u| u.user_id.clone()), rows: Vec::new() });
    };
    let (user_id, principals) = principals(ctx, end_user);
    let read = store.limits_of_each(&principals).await.map_err(store_error)?;
    let mut rows = Vec::with_capacity(principals.len());
    for ((t, id), limits) in principals.into_iter().zip(read) {
        if limits.as_ref().and_then(|l| l.allowed_models.as_ref()).is_some_and(|allowed| !allowed.iter().any(|m| m == model_id)) {
            return Err(not_allowed(match t {
                EntityType::OrgCap => format!("the gateway does not let this organization use model '{model_id}'"),
                _ => format!("model '{model_id}' is not in the {} allowlist", t.as_str()),
            }));
        }
        rows.push((t, id, limits));
    }
    Ok(HeldTo { user_id, rows })
}

/// The slots a request holds for as long as it is in flight, of everyone in
/// `held_to` who may have only so many of them at once. A quote that fetches a
/// file takes these, and nothing else that [`admit`] asks of a generation.
pub async fn slots_of(state: &AppState, held_to: &HeldTo) -> Result<Vec<SlotGuard>, Response> {
    let mut slots = Vec::new();
    for (t, id, limits) in &held_to.rows {
        let Some(max) = limits.as_ref().and_then(|l| l.max_parallel_requests) else { continue };
        slots.push(acquire_slot(&state.rate_limiter, *t, id, max).await.map_err(|refusal| parallel_refusal(*t, max, refusal))?);
    }
    Ok(slots)
}

/// What a caller may generate with ([`models_of`]).
#[derive(Debug, Default)]
pub struct CallersModels {
    /// The model ids, or None when nothing narrows them.
    pub allowed: Option<std::collections::HashSet<String>>,
    /// Whether the gateway's own vendor keys are closed to its org, so that it
    /// can generate only with what runs on the org's.
    pub own_keys_only: bool,
}

/// The models `ctx`'s caller may generate with: the org's pool and the app's
/// access, and every allowlist their limits set, since [`may_use`] refuses a
/// model that is outside any one of them. And whether on the gateway's keys.
pub async fn models_of(state: &AppState, ctx: Option<&KeyContext>) -> Result<CallersModels, sqlx::Error> {
    let (org_id, app_id) = (ctx.and_then(|c| c.org_id.as_deref()), ctx.and_then(|c| c.app_id.as_deref()));
    let (pool, access) = state.db.models_allowed(org_id, app_id).await?;
    let mut lists: Vec<Vec<String>> = Vec::new();
    lists.extend(pool.limits().then_some(pool.models));
    lists.extend(access.limits().then_some(access.models));
    let mut own_keys_only = false;
    if let Some(store) = state.db.management() {
        let (_, principals) = principals(ctx, None);
        let now = Utc::now();
        for ((t, id), read) in principals.iter().zip(store.limits_of_each(&principals).await?) {
            lists.extend(read.as_ref().and_then(|l| l.allowed_models.clone()));
            own_keys_only |= *t == EntityType::OrgCap && in_force(state, (*t, id, org_id), read, now).is_some_and(|limits| closes_the_gateways_keys(&limits));
        }
    }
    let allowed = lists.into_iter().map(|list| list.into_iter().collect::<std::collections::HashSet<_>>()).reduce(|so_far, list| &so_far & &list);
    Ok(CallersModels { allowed, own_keys_only })
}

// ─── What holds now ──────────────────────────────────────────────────────────

/// `limits` as the window that runs at `now` has them: when theirs has lapsed,
/// the one after it, with nothing spent.
pub fn as_of(mut limits: EntityLimits, now: DateTime<Utc>) -> EntityLimits {
    if let Some((next, day)) = budget::lapsed_window_next_reset(limits.budget_duration.as_deref(), limits.budget_reset_at, limits.budget_day, now) {
        limits.spend_usd = 0.0;
        limits.soft_budget_alerted_at = None;
        limits.hard_budget_alerted_at = None;
        limits.budget_reset_at = Some(next);
        limits.budget_day = Some(day);
    }
    limits
}

/// Whose limits: the kind of principal, its id, and its org's.
pub type Whose<'a> = (EntityType, &'a str, Option<&'a str>);

/// The budget the gateway gives principal `t` of `org_id` while it has no
/// limits of its own. None for the org a single-tenant deployment runs on: it
/// is the operator's own.
pub fn default_budget(state: &AppState, t: EntityType, org_id: Option<&str>) -> Option<DefaultBudget> {
    let org_id = org_id?;
    if t == EntityType::OrgCap && state.mode == Mode::SingleTenant && org_id == DEFAULT_ORG_ID {
        return None;
    }
    state.router.default_budget(t)
}

/// The kinds that have no default in `org_id` now: a row that follows one is
/// kept for its spend, and holds nobody.
pub fn without_default(state: &AppState, org_id: &str) -> Vec<EntityType> {
    [EntityType::OrgCap, EntityType::EndUser].into_iter().filter(|t| default_budget(state, *t, Some(org_id)).is_none()).collect()
}

/// What holds a principal at `now`, given its row as it was `read`: the window
/// that runs then, and for whoever has no limits of its own the gateway's
/// default as it is now, on what it has spent. That is so before its first
/// request too, when it has no row. `None` when nothing holds it.
pub fn in_force(state: &AppState, (t, entity_id, org_id): Whose<'_>, read: Option<EntityLimits>, now: DateTime<Utc>) -> Option<EntityLimits> {
    if let Some(own) = read.as_ref().filter(|row| !row.follows_default) {
        return Some(as_of(own.clone(), now));
    }
    let default = default_budget(state, t, org_id)?;
    let row = read.unwrap_or_else(|| EntityLimits {
        entity_type: t,
        entity_id: entity_id.to_string(),
        org_id: org_id.map(str::to_string),
        max_budget_usd: None,
        soft_budget_usd: None,
        budget_duration: None,
        spend_usd: 0.0,
        budget_reset_at: None,
        budget_day: None,
        soft_budget_alerted_at: None,
        hard_budget_alerted_at: None,
        allowed_models: None,
        max_parallel_requests: None,
        rpm_limit: None,
        metadata: None,
        follows_default: true,
        created_at: now,
        updated_at: now,
        entity_name: None,
        left_out: Vec::new(),
    });
    // The window first: one that ran out before the default changed is empty.
    Some(default.over(as_of(row, now), now))
}

/// A principal's limits, as they hold now and as its row then says: what is
/// charged is charged on the row.
pub async fn load_current(state: &AppState, store: &dyn ManagementStore, whose: Whose<'_>) -> Result<Option<EntityLimits>, sqlx::Error> {
    let read = store.get_limits(whose.0, whose.1).await?;
    bring_current(state, store, whose, read).await
}

/// [`load_current`], for the row as it was `read`: what [`in_force`] says that
/// the row doesn't is written on it.
async fn bring_current(
    state: &AppState,
    store: &dyn ManagementStore,
    whose: Whose<'_>,
    read: Option<EntityLimits>,
) -> Result<Option<EntityLimits>, sqlx::Error> {
    let now = Utc::now();
    let Some(current) = in_force(state, whose, read.clone(), now) else { return Ok(None) };
    if read.as_ref() == Some(&current) {
        return Ok(Some(current));
    }
    let (t, id, org_id) = whose;
    if let Some(row) = &read {
        let EntityLimits { budget_reset_at: ends, budget_day: day, .. } = as_of(row.clone(), now);
        if ends != row.budget_reset_at && !store.roll_limits_window(t, id, row.budget_reset_at, ends, day).await? {
            // Another request rolled it first.
            return store.get_limits(t, id).await;
        }
    }
    match default_budget(state, t, org_id).zip(org_id).filter(|(default, _)| current.follows_default && !read.as_ref().is_some_and(|row| default.is_of(row))) {
        None => Ok(Some(current)),
        // Another of its first requests may have made the row since, or
        // somebody have given it limits of its own.
        Some((default, org)) => match store.follow_default(t, id, org, &default, current.budget_reset_at, now).await? {
            Some(row) => Ok(Some(row)),
            None => store.get_limits(t, id).await,
        },
    }
}

// ─── Guard ───────────────────────────────────────────────────────────────────

/// What a request came to, for the limits it counts against.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Charge {
    /// What it is charged.
    usd: f64,
    /// What a vendor may bill the gateway for it, at that price: what counts
    /// against what the gateway's operator lets the org use. What ran on the
    /// org's own vendor key, or came from the cache, costs the operator
    /// nothing.
    to_the_gateway: f64,
}

impl Charge {
    /// A request nothing came of, and no vendor bills.
    pub const NOTHING: Charge = Charge { usd: 0.0, to_the_gateway: 0.0 };

    /// A request that came to `usd`, on one of the gateway's own vendor keys
    /// or not.
    pub fn of(usd: f64, gateways_key: bool) -> Self {
        Self { usd, to_the_gateway: if gateways_key { usd } else { 0.0 } }
    }

    /// The same, where nobody got anything of it: it isn't charged, but its
    /// vendor may have made it, and bill it.
    pub fn undelivered(self) -> Self {
        Self { usd: 0.0, ..self }
    }

    /// What of it counts against `t`.
    fn on(self, t: EntityType) -> f64 {
        if t == EntityType::OrgCap {
            self.to_the_gateway
        } else {
            self.usd
        }
    }
}

/// What one billed request holds: its parallel-request slots, and its price on
/// its key's quota and on every limits row it counts against. Settle it once;
/// a guard dropped unsettled (its handler panicked) gives the price back by
/// itself.
#[derive(Debug)]
pub struct LimitGuard {
    /// What `key` and each of `charged` holds, as a [`Charge`] of the most the
    /// request may come to.
    reserved: Charge,
    /// The key whose quota holds it, and that hold's record.
    key: Option<(uuid::Uuid, Option<Live>)>,
    charged: Vec<Charged>,
    /// Whether the gateway's own vendor keys are closed to it.
    own_keys_only: bool,
    attribution: Attribution,
    _slots: Vec<SlotGuard>,
    release_to: ReleaseTo,
}

/// A principal's limits row a request is charged against, and the record of
/// what was reserved on it (migration 030), renewed while the guard holds
/// it. No record where nothing was reserved, or the store keeps none.
#[derive(Debug)]
struct Charged {
    limits: EntityLimits,
    record: Option<Live>,
}

/// The store an unsettled guard gives its reservations back to when dropped.
#[derive(Default)]
struct ReleaseTo(Option<Arc<dyn crate::db::DatabaseStore>>);

impl std::fmt::Debug for ReleaseTo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_some() { "ReleaseTo(store)" } else { "ReleaseTo(none)" })
    }
}

impl Drop for LimitGuard {
    /// What was reserved and never settled goes back, as `settle(0.0)` would
    /// (no alert: nothing was charged). In a task of its own, since a drop
    /// cannot await. The slots free themselves.
    fn drop(&mut self) {
        let Some(db) = self.release_to.0.take() else { return };
        let (reserved, key, charged) = (std::mem::replace(&mut self.reserved, Charge::NOTHING), self.key.take(), std::mem::take(&mut self.charged));
        if reserved == Charge::NOTHING || (key.is_none() && charged.is_empty()) {
            return;
        }
        // Tracked, so a stop lets it finish (src/shutdown.rs).
        let release = async move {
            if let Some((key, record)) = key {
                reservations::give_back_on_key(&*db, record, &key, reserved.usd).await;
            }
            for c in charged {
                let t = c.limits.entity_type;
                reservations::give_back_on_limits(&*db, c.record, t, &c.limits.entity_id, reserved.on(t)).await;
            }
        };
        if crate::shutdown::try_spawn_tracked(release).is_none() {
            tracing::warn!(
                reserved = reserved.usd,
                "a dropped request's reservations could not be given back outside a runtime; a sweep gives them back once their leases lapse"
            );
        }
    }
}

/// A principal whose limits a generation was charged against: what its
/// refund gives back to (L18).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChargedLimit {
    pub entity_type: EntityType,
    pub entity_id: String,
}

impl LimitGuard {
    /// A guard holding nothing yet, which gives back to `db` what it comes to
    /// hold if it is dropped unsettled.
    fn new(db: Arc<dyn crate::db::DatabaseStore>, attribution: Attribution) -> Self {
        LimitGuard {
            reserved: Charge::NOTHING,
            key: None,
            charged: Vec::new(),
            own_keys_only: false,
            attribution,
            _slots: Vec::new(),
            release_to: ReleaseTo(Some(db)),
        }
    }

    /// Who the request is attributed to, for its request-log row.
    pub fn attribution(&self) -> Attribution {
        self.attribution.clone()
    }

    /// Whether it may run on its org's own vendor keys alone: it isn't counted
    /// against what the gateway's operator lets the org use, because that
    /// doesn't cover it, or because the org has a key wherever it may go.
    pub fn own_keys_only(&self) -> bool {
        self.own_keys_only
    }

    /// Let others have its parallel-request slots. Its caller has been
    /// answered; what it holds of the budgets stays held until it is settled.
    pub fn give_up_its_slots(&mut self) {
        self._slots.clear();
    }

    /// The principals a request that comes to `charge` is charged against, as
    /// an async job's row records them at submit (`metadata.billing`), since
    /// its refund comes long after the guard is gone ([`billed`] reads it).
    ///
    /// The gateway's operator's row for the org stands beside the list, not in
    /// it. A server of the version before reads the list whole or not at all:
    /// an entry of a kind it doesn't know would cost the job its whole refund,
    /// while servers are upgraded one after the other.
    pub fn billing(&self, charge: Charge) -> serde_json::Value {
        let (caps, others): (Vec<&EntityLimits>, Vec<&EntityLimits>) =
            self.charged.iter().map(|c| &c.limits).partition(|l| l.entity_type == EntityType::OrgCap);
        let limits: Vec<ChargedLimit> = others.into_iter().map(|l| ChargedLimit { entity_type: l.entity_type, entity_id: l.entity_id.clone() }).collect();
        let mut billing = serde_json::json!({ "limits": limits });
        if let Some(cap) = caps.first().filter(|_| charge.to_the_gateway > 0.0) {
            billing[ORG_CAP] = cap.entity_id.clone().into();
        }
        billing
    }

    /// Hold the most a request of `keys` may come to, `dearest`, on `key`'s
    /// quota and on `rows`. Refused, some of it may be held: see
    /// [`Admitted::reserve`].
    async fn hold_all(&mut self, state: &AppState, key: Option<uuid::Uuid>, keys: Keys, rows: Vec<EntityLimits>, dearest: Dearest) -> Result<(), Response> {
        // It counts the price before the first hold, and lists only the rows
        // that hold it: dropped between two of them (its task cut off, or a
        // store call that panicked), it gives back exactly those (handlers
        // review #10).
        self.reserved = Charge { usd: dearest.of_all(), to_the_gateway: dearest.on_the_gateways };
        let (cap, others): (Vec<_>, Vec<_>) = rows.into_iter().partition(|l| l.entity_type == EntityType::OrgCap);
        for l in cap {
            let refused = if keys == Keys::Own || used_up(&l) { Some(l) } else { self.hold(state, l).await? };
            let Some(l) = refused else { continue };
            if keys == Keys::Gateways {
                return Err(over_budget(state, &l, Some(dearest.on_the_gateways)).await);
            }
            self.own_keys_only = true;
            self.reserved = Charge::of(dearest.on_its_own, false);
        }
        if let Some(key) = key.filter(|_| self.reserved.usd > 0.0) {
            match reservations::reserve_on_key(&*state.db, &key, self.reserved.usd).await.map_err(store_error)? {
                Reserved::Held(record) => self.key = Some((key, record)),
                Reserved::Refused => return Err(over_quota(state, Some(key), Some(self.reserved.usd)).await),
            }
        }
        for l in others {
            if let Some(l) = self.hold(state, l).await? {
                return Err(over_budget(state, &l, Some(self.reserved.usd)).await);
            }
        }
        Ok(())
    }

    /// Hold on the row `limits` what the request may come to there: one without
    /// a cap too, since it tracks spend. A row with no room for it is given back.
    async fn hold(&mut self, state: &AppState, limits: EntityLimits) -> Result<Option<EntityLimits>, Response> {
        let amount = self.reserved.on(limits.entity_type);
        let mut record = None;
        if let Some(store) = state.db.management().filter(|_| amount > 0.0) {
            match reservations::reserve_on_limits(&*state.db, store, limits.entity_type, &limits.entity_id, amount).await.map_err(store_error)? {
                Reserved::Held(held) => record = held,
                Reserved::Refused => return Ok(Some(limits)),
            }
        }
        self.charged.push(Charged { limits, record });
        Ok(None)
    }

    /// Settle every reservation to what the request came to
    /// ([`Charge::NOTHING`] releases them), then alert on any budget this
    /// request brought to its threshold. Call exactly once.
    pub async fn settle(&mut self, state: &AppState, charge: Charge) {
        if let Some((key, record)) = self.key.take() {
            reservations::settle_on_key(&state.db, record, &key, self.reserved.usd, charge.usd).await;
        }
        let charged = std::mem::take(&mut self.charged);
        let reserved = std::mem::replace(&mut self.reserved, Charge::NOTHING);
        let Some(store) = state.db.management() else { return };
        for Charged { limits, record } in charged {
            let (held, actual) = (reserved.on(limits.entity_type), charge.on(limits.entity_type));
            let spend = reservations::settle_on_limits(&state.db, store, record, &limits, held, actual).await;
            if actual > charge.usd {
                say_undelivered(&limits.entity_id, actual, None);
            }
            let Some(counted) = spend else { continue };
            let needed = turned_away(&limits, counted, None);
            if actual > 0.0 {
                alert_on_budgets(state, store, &limits, counted, needed).await;
            }
        }
    }
}

/// Where a job's row names the org whose allowance from the gateway's operator
/// it counts against: beside `limits` in `metadata.billing`.
const ORG_CAP: &str = "org_cap";

/// Whom a job is charged against besides its key, by its row's `metadata`: what
/// its submit recorded ([`LimitGuard::billing`]), or a server of the version
/// before, which knew no `org_cap`.
pub(crate) fn billed(metadata: Option<&serde_json::Value>) -> Vec<ChargedLimit> {
    let Some(billing) = metadata.and_then(|m| m.get("billing")) else { return Vec::new() };
    let mut limits: Vec<ChargedLimit> = billing.get("limits").and_then(|l| serde_json::from_value(l.clone()).ok()).unwrap_or_default();
    let cap = billing.get(ORG_CAP).and_then(|org| org.as_str());
    limits.extend(cap.map(|org| ChargedLimit { entity_type: EntityType::OrgCap, entity_id: org.to_string() }));
    limits
}

/// Whom a job that came to nothing gives its price back to: everyone it was
/// charged against, less what the gateway's operator lets its org use unless
/// its vendor `made` nothing. A vendor goes on with most jobs whoever cancels
/// them, and one whose result can't be delivered was made: the gateway is
/// billed for both, and whoever submitted and cancelled all day would never
/// reach the operator's budget.
pub(crate) fn owed_back(metadata: Option<&serde_json::Value>, made: Made) -> Vec<ChargedLimit> {
    let mut all = billed(metadata);
    all.retain(|limit| made == Made::Nothing || limit.entity_type != EntityType::OrgCap);
    all
}

/// Say that `usd` for what nobody got (the job `id`, if it was one) stays on
/// what the gateway's operator lets the org `org_id` use. The operator asks why
/// a budget is used up, and every report reads $0 for it.
fn say_undelivered(org_id: &str, usd: f64, id: Option<&str>) {
    tracing::info!(
        org_id,
        usd,
        generation_id = id,
        "nobody got what this request asked for, but its vendor may bill it: it counts against what the gateway lets this organization use"
    );
}

/// [`say_undelivered`] of the job `id`, by its `metadata`, once it has come to
/// nothing and given back `usd`, its price, to everyone else.
pub(crate) fn say_undelivered_job(id: &str, metadata: Option<&serde_json::Value>, usd: f64) {
    for cap in billed(metadata).iter().filter(|limit| limit.entity_type == EntityType::OrgCap && usd > 0.0) {
        say_undelivered(&cap.entity_id, usd, Some(id));
    }
}

/// Give what the operator lets an org use back `usd`, the price of its
/// cancelled job with `metadata`: by its vendor's word it never ran, or came to
/// nothing that it bills.
pub(crate) async fn let_go_by_its_vendor(db: &dyn crate::db::DatabaseStore, metadata: Option<&serde_json::Value>, usd: f64) {
    for cap in billed(metadata).into_iter().filter(|limit| limit.entity_type == EntityType::OrgCap) {
        reservations::give_back_on_limits(db, None, cap.entity_type, &cap.entity_id, usd).await;
    }
}

/// Whether `limits` let an org run nothing at all on the gateway's own vendor
/// keys, what litegen has no price for included.
fn closes_the_gateways_keys(limits: &EntityLimits) -> bool {
    limits.entity_type == EntityType::OrgCap && limits.max_budget_usd.is_some_and(|max| max <= 0.0)
}

/// Whether the hard budget of `limits` has no room for `usd` beside `spend`, as
/// the database compares them (`reservations_sql::fits`).
fn no_room(limits: &EntityLimits, spend: f64, usd: f64) -> bool {
    limits.max_budget_usd.is_some_and(|max| spend + usd > max + budget::HAIR)
}

/// Whether nothing is left of the budget of `limits`.
fn used_up(limits: &EntityLimits) -> bool {
    limits.max_budget_usd.is_some_and(|max| budget::reached(limits.spend_usd, max))
}

/// What the gateway's operator lets `ctx`'s org use, as it holds now.
async fn org_cap(state: &AppState, ctx: Option<&KeyContext>) -> Result<Option<EntityLimits>, sqlx::Error> {
    let (Some(org), Some(store)) = (ctx.and_then(|c| c.org_id.as_deref()), state.db.management()) else { return Ok(None) };
    let read = store.get_limits(EntityType::OrgCap, org).await?;
    Ok(in_force(state, (EntityType::OrgCap, org, Some(org)), read, Utc::now()))
}

/// Whether what the gateway's operator lets `ctx`'s org use covers `usd` more
/// on the gateway's own vendor keys, as [`Admitted::reserve`] would find now.
pub async fn covers(state: &AppState, ctx: Option<&KeyContext>, usd: f64) -> Result<bool, sqlx::Error> {
    let Some(limits) = org_cap(state, ctx).await? else { return Ok(true) };
    Ok(!used_up(&limits) && !no_room(&limits, limits.spend_usd, usd))
}

/// The most that a request needed which a hard budget turned away, by the
/// budget's row, with the end of its window.
type TurnedAway = HashMap<(EntityType, String), (Option<DateTime<Utc>>, f64)>;
static TURNED_AWAY: LazyLock<Mutex<TurnedAway>> = LazyLock::new(Default::default);

/// What the requests that the hard budget of `limits` turned away needed, `now`
/// among them: the most of it. Others under way may have held the rest, so
/// whether the budget is used up shows once they have settled, when nobody may
/// be asking any more. None once there is room for it beside all that is
/// `counted`: whoever uses that room later is no reason to alert. And one that
/// the budget wouldn't cover with nothing spent either says nothing of what is
/// left: its alert would be the only one of the window.
fn turned_away(limits: &EntityLimits, counted: f64, now: Option<f64>) -> Option<f64> {
    let (row, window) = ((limits.entity_type, limits.entity_id.clone()), limits.budget_reset_at);
    let mut all = TURNED_AWAY.lock().unwrap_or_else(|p| p.into_inner());
    let before = all.remove(&row).filter(|(ends, _)| *ends == window).map(|(_, usd)| usd);
    let most = before.into_iter().chain(now).filter(|usd| !no_room(limits, 0.0, *usd)).reduce(f64::max)?;
    if limits.hard_budget_alerted_at.is_some() || !no_room(limits, counted, most) {
        return None;
    }
    all.insert(row, (window, most));
    Some(most)
}

/// Raise the alerts that are due on the budgets of `limits`, whose row has
/// `counted` so much. That is with all that requests under way may come to, and
/// they may come to nothing: an alert that went by it said that a budget was used
/// up when nothing was spent, and was none any more when it was. So it goes by
/// what is settled. A hard budget alerts when it is used up, or has no room for
/// what one [`turned_away`] `needed`.
async fn alert_on_budgets(state: &AppState, store: &dyn ManagementStore, limits: &EntityLimits, counted: f64, needed: Option<f64>) {
    let due = |spend: f64| {
        let soft = limits.soft_budget_usd.filter(|_| limits.soft_budget_alerted_at.is_none()).is_some_and(|at| budget::reached(spend, at));
        let full = limits.max_budget_usd.is_some_and(|max| budget::reached(spend, max)) || needed.is_some_and(|usd| no_room(limits, spend, usd));
        let hard = full && limits.hard_budget_alerted_at.is_none();
        [soft.then_some(BudgetKind::Soft), hard.then_some(BudgetKind::Hard)].into_iter().flatten()
    };
    // No more is settled than is counted, so nearly every request ends here.
    if due(counted).next().is_none() {
        return;
    }
    let settled = match state.db.reservations() {
        None => counted,
        Some(records) => match records.settled_and_held(limits.entity_type, &limits.entity_id).await {
            Ok(Some((settled, _))) => settled,
            Ok(None) => return,
            Err(e) => {
                tracing::warn!(error = %e, entity_type = limits.entity_type.as_str(), entity_id = %limits.entity_id, "could not read what is spent of a budget, so no alert tells of it now");
                return;
            }
        },
    };
    for budget in due(settled) {
        if budget == BudgetKind::Hard {
            TURNED_AWAY.lock().unwrap_or_else(|p| p.into_inner()).remove(&(limits.entity_type, limits.entity_id.clone()));
        }
        raise_budget_alert(state, store, limits, budget, settled).await;
    }
}

/// Say, once per window, that a budget of `limits` was reached: an audit entry
/// and the gateway's alert webhook.
async fn raise_budget_alert(state: &AppState, store: &dyn ManagementStore, limits: &EntityLimits, budget: BudgetKind, spend: f64) {
    let (event, alerted) = match budget {
        BudgetKind::Soft => ("budget.soft_limit_reached", limits.soft_budget_alerted_at),
        BudgetKind::Hard => ("budget.hard_limit_reached", limits.hard_budget_alerted_at),
    };
    if alerted.is_some() {
        return;
    }
    let now = Utc::now();
    match store.mark_budget_alerted(limits.entity_type, &limits.entity_id, budget, now).await {
        Ok(true) => {}
        Ok(false) => return, // another request alerted this window already
        Err(e) => {
            tracing::warn!(error = %e, event, "failed to record a budget alert");
            return;
        }
    }
    let payload = serde_json::json!({
        "type": event,
        "entity_type": limits.entity_type,
        "entity_id": limits.entity_id,
        "org_id": limits.org_id,
        "spend_usd": spend,
        "soft_budget_usd": limits.soft_budget_usd,
        "max_budget_usd": limits.max_budget_usd,
        "budget_reset_at": limits.budget_reset_at,
        "at": now,
    });
    use crate::api::audit::{audit_org, entry, Actor};
    let entry = entry(
        Actor::system(),
        audit_org(state.mode, limits.org_id.clone()),
        event,
        &format!("{}_limits", limits.entity_type.as_str()),
        &limits.entity_id,
        Some(payload.clone()),
    );
    if let Err(e) = state.db.insert_audit_log(&entry).await {
        tracing::warn!(error = %e, event, "failed to audit a budget alert");
    }
    let says = super::alerts::budget_reached(&*state.db, state.mode, limits, budget == BudgetKind::Hard, spend).await;
    super::alerts::tell(crate::access::present::Presenting::of(state), event, limits.org_id.as_deref(), &says, payload).await;
}

/// The 402 for a request the hard budget of `limits` refuses, alerted on. It
/// `needs` so many dollars, where that is known already.
async fn over_budget(state: &AppState, limits: &EntityLimits, needs: Option<f64>) -> Response {
    let mut now = limits.clone();
    if let Some(store) = state.db.management() {
        // What was spent since the row was read is why there is no room.
        if let Ok(Some(row)) = store.get_limits(limits.entity_type, &limits.entity_id).await {
            now.spend_usd = now.spend_usd.max(row.spend_usd);
        }
        // There is no reaching a budget of nothing.
        if limits.max_budget_usd.is_none_or(|max| max > 0.0) {
            // Before what is settled is read: whoever settles next knows of it.
            let needed = turned_away(&now, now.spend_usd, needs);
            alert_on_budgets(state, store, &now, now.spend_usd, needed).await;
        }
    }
    error(StatusCode::PAYMENT_REQUIRED, "budget_exceeded", &budget_refusal(&now, needs))
}

/// Why the hard budget of `limits` refuses a request that `needs` so much: whose
/// budget it is, what is left of it, and when it starts again. What the
/// gateway's operator lets an org use is news to its Owner, who sets every other
/// budget of the org and can't lift this one: so that says what still works.
fn budget_refusal(limits: &EntityLimits, needs: Option<f64>) -> String {
    let again = limits.budget_reset_at.map(|at| format!(". It starts again on {}", at.format("%Y-%m-%d %H:%M UTC"))).unwrap_or_default();
    let max = limits.max_budget_usd.unwrap_or_default();
    let whose = match limits.entity_type {
        EntityType::Key => "the API key's budget",
        EntityType::App => "the application's budget",
        EntityType::Org => "the organization's budget",
        EntityType::Member => "the member's budget",
        EntityType::EndUser => "the end user's budget",
        EntityType::OrgCap => "the gateway's budget for this organization",
    };
    let own = "it can generate on its own key for a model's vendor (stored under Providers in the dashboard)";
    if closes_the_gateways_keys(limits) {
        return format!("the gateway's vendor keys are not for this organization to use: {own}");
    }
    let why = match needs.filter(|_| !used_up(limits)) {
        Some(usd) => format!("this request needs {}, and {whose} of {} has {} left{again}", dollars(usd), dollars(max), dollars(max - limits.spend_usd)),
        None => format!("{whose} of {} is used up{again}", dollars(max)),
    };
    if limits.entity_type == EntityType::OrgCap {
        format!("{why}. Meanwhile {own}")
    } else {
        why
    }
}

/// The 402 for a request that `needs` more than is left of the quota of `key`,
/// or that comes when nothing is. Most who set one take it for a month's: so it
/// says that it isn't, and what is.
async fn over_quota(state: &AppState, key: Option<uuid::Uuid>, needs: Option<f64>) -> Response {
    let row = match key {
        Some(key) => state.db.get_api_key(&key).await.ok().flatten(),
        None => None,
    };
    let of = |quota: f64, used: f64| match needs.filter(|_| !budget::reached(used, quota)) {
        Some(usd) => format!("this request needs {}, and the API key has {} left of its quota of {}", dollars(usd), dollars(quota - used), dollars(quota)),
        None => format!("the API key's quota of {} is used up", dollars(quota)),
    };
    let why = row
        .and_then(|key| Some(of(key.token_quota?, key.tokens_used)))
        .unwrap_or_else(|| "the API key's quota has too little left for this request".to_string());
    let message = format!("{why}. A quota is for the key's whole life and doesn't start again: for so much a month, set a budget");
    error(StatusCode::PAYMENT_REQUIRED, "quota_exceeded", &message)
}

/// What a request asks for, as far as its limits judge it before its price is
/// known.
#[derive(Debug, Clone, Copy)]
pub struct Asked<'a> {
    pub model_id: &'a str,
    /// Whether it costs anything, which is all that a budget already spent
    /// needs to know. None while the cache may yet answer it for nothing
    /// ([`Admitted::free`]).
    pub costs: Option<bool>,
    /// Whose vendor keys it may run on.
    pub keys: Keys,
}

/// A request [`admit`] let in: its parallel slots are held, its price not yet.
#[derive(Debug)]
pub struct Admitted {
    guard: LimitGuard,
    key: Option<uuid::Uuid>,
    keys: Keys,
    rows: Vec<EntityLimits>,
}

/// Apply every limit that needs no price to a request for what it `asked`. See
/// the module docs.
pub async fn admit(state: &AppState, ctx: Option<&KeyContext>, req: &RequestAttribution, asked: Asked<'_>) -> Result<Admitted, Response> {
    let HeldTo { user_id, rows: held_to } = may_use(state, ctx, req.end_user.as_deref(), asked.model_id).await?;

    if asked.costs == Some(true) && ctx.and_then(|c| c.quota_remaining).is_some_and(|left| left <= budget::HAIR) {
        return Err(over_quota(state, ctx.and_then(|c| c.key_id), None).await);
    }

    let key = ctx.and_then(|c| c.key_id);
    let attribution = Attribution { key_id: key.map(|k| k.to_string()), user_id, end_user: req.end_user.clone(), tags: req.tags.clone() };
    let mut guard = LimitGuard::new(state.db.clone(), attribution);
    let Some(store) = state.db.management() else { return Ok(Admitted { guard, key, keys: asked.keys, rows: Vec::new() }) };

    // End user: refuse a blocked one, record first sight / last seen.
    let org_id = ctx.and_then(|c| c.org_id.as_deref());
    if let (Some(org), Some(eu)) = (org_id, req.end_user.as_deref()) {
        let known = store.get_end_user(org, eu).await.map_err(store_error)?;
        if known.as_ref().is_some_and(|row| row.blocked) {
            return Err(error(StatusCode::FORBIDDEN, "end_user_blocked", &format!("end user '{eu}' is blocked")));
        }
        let now = Utc::now();
        if known.and_then(|row| row.last_seen_at).is_none_or(|at| now - at >= SEEN_AGAIN_AFTER) {
            store.touch_end_user(org, eu, now).await.map_err(store_error)?;
        }
    }

    let mut rows = Vec::new();
    for (t, id, read) in held_to {
        rows.extend(bring_current(state, store, (t, &id, org_id), read).await.map_err(store_error)?);
    }

    // Cheap, side-effect-free checks first.
    for l in &rows {
        // What the gateway's operator lets the org use is asked only of what
        // may run on the gateway's keys. One that may run on either goes on,
        // to the org's own if need be ([`Admitted::reserve`]).
        let of_the_gateway = l.entity_type == EntityType::OrgCap;
        let asked_of_it = !of_the_gateway || asked.keys == Keys::Gateways;
        // What litegen has no price for a vendor may bill all the same, so that
        // needs something left of the operator's budget as well. The others count
        // what the request is charged: nothing.
        if asked_of_it && used_up(l) && asked.costs.is_some_and(|costs| costs || of_the_gateway) {
            return Err(over_budget(state, l, None).await);
        }
    }
    for l in &rows {
        if let Some(max) = l.max_parallel_requests {
            match acquire_slot(&state.rate_limiter, l.entity_type, &l.entity_id, max).await {
                Ok(slot) => guard._slots.push(slot),
                Err(refusal) => return Err(parallel_refusal(l.entity_type, max, refusal)),
            }
        }
        if let Some(rpm) = l.rpm_limit.filter(|r| *r > 0) {
            if let Err(refusal) = state.rate_limiter.try_take(bucket_id(l.entity_type, &l.entity_id), rpm).await {
                return Err(rate_refusal(l.entity_type, rpm, refusal));
            }
        }
    }

    Ok(Admitted { guard, key, keys: asked.keys, rows })
}

impl Admitted {
    /// Whether it is known already, before its price, that it may run on its
    /// org's own vendor keys alone: nothing is left for it of what the gateway's
    /// operator lets the org use.
    pub fn own_keys_only(&self) -> bool {
        self.keys == Keys::Either && self.rows.iter().any(|l| l.entity_type == EntityType::OrgCap && used_up(l))
    }

    /// The guard of a request that costs nobody anything, the cache having had its
    /// answer: it holds its slots, and nothing of any budget.
    pub fn free(self) -> LimitGuard {
        self.guard
    }

    /// Hold the most the request may come to on its key's quota and on every row
    /// it counts against. Refused, it holds nothing.
    ///
    /// What the gateway's operator lets the org use is asked first, for the
    /// dearest deployment on the gateway's keys: what the org's own keys do costs
    /// the operator nothing. Where that isn't covered, a request that may run on
    /// the org's own keys too stays on them ([`LimitGuard::own_keys_only`]), and
    /// comes to no more than they cost.
    pub async fn reserve(self, state: &AppState, dearest: Dearest) -> Result<LimitGuard, Response> {
        let Admitted { mut guard, key, keys, rows } = self;
        match guard.hold_all(state, key, keys, rows, dearest.each(|usd| usd.max(0.0))).await {
            Ok(()) => Ok(guard),
            Err(refused) => {
                guard.settle(state, Charge::NOTHING).await;
                Err(refused)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::middleware::rate_limit::RateLimiter;
    use crate::shared::testing::{dead_redis, two_shared_limiters};
    use std::time::{Duration, Instant};

    /// The headers' attribution, or the code it is refused with.
    fn attributed(headers: &[(&'static str, &str)]) -> Result<RequestAttribution, &'static str> {
        let mut h = HeaderMap::new();
        for (name, value) in headers {
            h.insert(*name, axum::http::HeaderValue::from_bytes(value.as_bytes()).unwrap());
        }
        RequestAttribution::from_headers(&h).map_err(|e| e.code)
    }

    #[test]
    fn attribution_headers_are_trimmed_and_deduped_and_have_limits() {
        let a = attributed(&[(END_USER_HEADER, "  cust-42 "), (TAGS_HEADER, "b, a ,,a, c")]).unwrap();
        assert_eq!((a.end_user.as_deref(), a.tags), (Some("cust-42"), vec!["a".to_string(), "b".into(), "c".into()]));

        let tags = |n: usize| (0..n).map(|i| format!("t{i:02}")).collect::<Vec<_>>().join(",");
        assert_eq!(attributed(&[(TAGS_HEADER, &tags(MAX_TAGS))]).unwrap().tags.len(), MAX_TAGS);
        assert_eq!(attributed(&[(TAGS_HEADER, &format!("mcp,{}", tags(MAX_TAGS)))]).unwrap().tags.len(), MAX_TAGS + 1, "litegen's own tag isn't the caller's");
        assert_eq!(attributed(&[(TAGS_HEADER, &tags(MAX_TAGS + 1))]), Err("invalid_tags"));
        assert_eq!(attributed(&[(END_USER_HEADER, &"é".repeat(256))]).unwrap().end_user.unwrap().chars().count(), 256);
        assert_eq!(attributed(&[(END_USER_HEADER, &"é".repeat(257))]), Err("invalid_end_user"));
    }

    #[test]
    fn missing_or_blank_headers_mean_no_attribution() {
        assert_eq!(attributed(&[(END_USER_HEADER, "   ")]), Ok(RequestAttribution::default()));
        assert_eq!(attributed(&[]), Ok(RequestAttribution::default()));
    }

    #[test]
    fn parallel_slots_cap_and_free_on_drop() {
        let id = format!("slot-test-{}", uuid::Uuid::new_v4());
        let a = ParallelSlot::try_acquire(EntityType::Key, &id, 2).unwrap();
        let b = ParallelSlot::try_acquire(EntityType::Key, &id, 2).unwrap();
        assert!(ParallelSlot::try_acquire(EntityType::Key, &id, 2).is_none());
        assert_eq!(in_flight(EntityType::Key, &id), 2);
        drop(a);
        assert_eq!(in_flight(EntityType::Key, &id), 1);
        let _c = ParallelSlot::try_acquire(EntityType::Key, &id, 2).unwrap();
        drop(b);
        assert_eq!(in_flight(EntityType::Key, &id), 1);
    }

    #[test]
    fn bucket_ids_are_stable_and_distinct_per_entity() {
        // Worked out by hand. A server of another version, on the same Redis, counts in the same one.
        assert_eq!(bucket_id(EntityType::Key, "k1").to_string(), "cdee32a1-d59c-20de-570b-f12839ba948e");
        assert_ne!(bucket_id(EntityType::Org, "o1"), bucket_id(EntityType::App, "o1"));
        assert_ne!(bucket_id(EntityType::Org, "o1"), bucket_id(EntityType::Org, "o2"));
    }

    #[tokio::test]
    async fn a_rate_refusal_is_a_429_with_retry_after_or_the_fixed_503() {
        use crate::api::middleware::rate_limit::LimitRefusal;

        let resp = rate_refusal(EntityType::Org, 60, LimitRefusal::Exceeded { retry_after_secs: 3 });
        assert_eq!(resp.status(), StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(resp.headers().get("retry-after").unwrap(), "3");
        let body = axum::body::to_bytes(resp.into_body(), 1 << 16).await.unwrap();
        let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(v["error"]["code"], "rate_limit_exceeded", "{v}");
        assert_eq!(v["error"]["message"], "org rate limit of 60 requests/minute exceeded", "{v}");

        let resp = rate_refusal(EntityType::Org, 60, LimitRefusal::Unverifiable);
        assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(resp.headers().get("retry-after").unwrap(), "1");
        let body = axum::body::to_bytes(resp.into_body(), 1 << 16).await.unwrap();
        let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(v["error"]["code"], "rate_limit_unverifiable", "{v}");
    }

    // ─── Parallel refusals, and requests over shared slots ────────────────────
    //
    // The Redis ones need `LITEGEN_REDIS_TEST_URL` and skip themselves without
    // it; the ones on `dead_redis` need no container. The slots themselves are
    // tested in `slots`.

    #[tokio::test]
    async fn a_parallel_refusal_is_a_429_with_retry_after_or_the_fixed_503() {
        let resp = parallel_refusal(EntityType::Key, 3, LimitRefusal::Exceeded { retry_after_secs: 0 });
        assert_eq!(resp.status(), StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(resp.headers().get("retry-after").unwrap(), "1");
        let body = axum::body::to_bytes(resp.into_body(), 1 << 16).await.unwrap();
        let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(
            v,
            serde_json::json!({ "error": {
                "message": "key has 3 requests in flight already",
                "type": "rate_limit_error",
                "code": "parallel_limit_exceeded",
                "retryable": true
            } })
        );

        let resp = parallel_refusal(EntityType::Key, 3, LimitRefusal::Unverifiable);
        assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(resp.headers().get("retry-after").unwrap(), "1");
        let body = axum::body::to_bytes(resp.into_body(), 1 << 16).await.unwrap();
        let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(v["error"]["code"], "rate_limit_unverifiable", "{v}");
    }

    /// A replica: its own limiter over `db`, which holds the principals' limits.
    async fn replica(db: Arc<crate::db::sqlite::SqliteDatabase>, limiter: Arc<RateLimiter>) -> AppState {
        use crate::config::{AppConfig, CacheGlobalConfig};
        let registry = Arc::new(crate::proxy::registry::ProviderRegistry::new());
        let cache = Arc::new(crate::proxy::cache::GenerationCache::new(&CacheGlobalConfig::default()));
        let router = Arc::new(crate::proxy::router::ProxyRouter::new(registry, cache, Arc::new(AppConfig::default())));
        let materializer = Arc::new(crate::proxy::materializer::Materializer::new());
        AppState {
            router,
            db,
            master_key: None,
            registry: Arc::new(crate::capabilities::CapabilityRegistry::shipped()),
            materializer,
            rate_limiter: limiter,
            in_flight: Arc::new(crate::api::middleware::backpressure::InFlightLimit::new(64)),
            oauth: crate::auth::oauth::OAuthConfig::default(),
            mode: crate::config::Mode::SingleTenant,
            secrets_key: None,
            dev: crate::config::DevFlags::default(),
            allow_password: true,
        }
    }

    /// A key capped at one request in flight, and the context it calls with.
    async fn capped_key(db: &crate::db::sqlite::SqliteDatabase) -> KeyContext {
        use crate::db::{prelude::*, DatabaseStore};
        let key_id = db.create_api_key("capped", &uuid::Uuid::new_v4().to_string(), "lg-cap", Some(10.0), None, "generate", None).await.unwrap().id;
        let now = Utc::now();
        db.management()
            .expect("sqlite has a management store")
            .insert_limits(&EntityLimits {
                entity_type: EntityType::Key,
                entity_id: key_id.to_string(),
                org_id: None,
                max_budget_usd: None,
                soft_budget_usd: None,
                budget_duration: None,
                spend_usd: 0.0,
                budget_reset_at: None,
                budget_day: None,
                soft_budget_alerted_at: None,
                hard_budget_alerted_at: None,
                allowed_models: None,
                max_parallel_requests: Some(1),
                rpm_limit: None,
                metadata: None,
                follows_default: false,
                created_at: now,
                updated_at: now,
                entity_name: None,
                left_out: Vec::new(),
            })
            .await
            .unwrap();
        KeyContext {
            key_id: Some(key_id),
            scopes: vec![],
            rpm_limit: None,
            quota_remaining: None,
            webhook_url: None,
            user: None,
            permissions: vec![],
            session_id: None,
            org_id: None,
            app_id: None,
            oauth_grant_id: None,
            owner: None,
        }
    }

    async fn error_code(resp: Response) -> (StatusCode, String) {
        let status = resp.status();
        let body = axum::body::to_bytes(resp.into_body(), 1 << 16).await.unwrap();
        let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
        (status, v["error"]["code"].as_str().unwrap_or_default().to_string())
    }

    /// Both steps at once, for a price known from the start.
    async fn begin(state: &AppState, ctx: Option<&KeyContext>, req: &RequestAttribution, model_id: &str, price: f64) -> Result<LimitGuard, Response> {
        admit(state, ctx, req, Asked { model_id, costs: Some(price > 0.0), keys: Keys::Gateways })
            .await?
            .reserve(state, Dearest::on(Keys::Gateways, price))
            .await
    }

    #[tokio::test]
    async fn parallel_requests_are_counted_across_replicas() {
        let Some((a, b)) = two_shared_limiters().await else { return };
        let db = Arc::new(crate::db::sqlite::SqliteDatabase::connect("sqlite::memory:").await.unwrap());
        let ctx = capped_key(&db).await;
        let (on_a, on_b) = (replica(db.clone(), a).await, replica(db, b).await);
        let none = RequestAttribution::default();

        let first = begin(&on_a, Some(&ctx), &none, "mock/image-gen", 0.0).await.unwrap();
        // The local counters are one per process, which these two "replicas"
        // share: a slot counted there would refuse on B for the wrong reason.
        assert_eq!(in_flight(EntityType::Key, &ctx.key_id.unwrap().to_string()), 0, "counted in Redis, not here");
        let refused = begin(&on_b, Some(&ctx), &none, "mock/image-gen", 0.0).await.unwrap_err();
        assert_eq!(error_code(refused).await, (StatusCode::TOO_MANY_REQUESTS, "parallel_limit_exceeded".to_string()));

        drop(first);
        // The release is a task the drop spawns: the slot is back a moment later.
        let deadline = Instant::now() + Duration::from_secs(2);
        while begin(&on_b, Some(&ctx), &none, "mock/image-gen", 0.0).await.is_err() {
            assert!(Instant::now() < deadline, "the slot did not come back within 2 s");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    #[tokio::test]
    async fn a_cap_fail_closed_cannot_check_answers_the_fixed_503() {
        let limiter = Arc::new(RateLimiter::with_shared(dead_redis(true).await));
        let db = Arc::new(crate::db::sqlite::SqliteDatabase::connect("sqlite::memory:").await.unwrap());
        let ctx = capped_key(&db).await;
        let state = replica(db, limiter).await;
        let refused = begin(&state, Some(&ctx), &RequestAttribution::default(), "mock/image-gen", 0.0).await.unwrap_err();
        assert_eq!(error_code(refused).await, (StatusCode::SERVICE_UNAVAILABLE, "rate_limit_unverifiable".to_string()));
    }

    /// What is counted against the key now: on its quota, and on its limits row.
    async fn counted(db: &crate::db::sqlite::SqliteDatabase, ctx: &KeyContext) -> (f64, f64) {
        use crate::db::prelude::*;
        let key = ctx.key_id.unwrap();
        (db.get_api_key(&key).await.unwrap().unwrap().tokens_used, spend_of(db, EntityType::Key, &key.to_string()).await)
    }

    /// What is counted against the key once it is `want`, or after 2 s: a
    /// dropped guard gives back in a task the drop spawns.
    async fn counted_once(db: &crate::db::sqlite::SqliteDatabase, ctx: &KeyContext, want: (f64, f64)) -> (f64, f64) {
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            let now = counted(db, ctx).await;
            if now == want || Instant::now() >= deadline {
                return now;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// A request that isn't counted against what the operator lets its org use
    /// must not end on one of the gateway's keys. A vendor may get one while the
    /// files the request names are read, after it was decided whose it runs on.
    #[tokio::test]
    async fn a_request_on_its_orgs_own_keys_stays_on_them() {
        let db = Arc::new(crate::db::sqlite::SqliteDatabase::connect("sqlite::memory:").await.unwrap());
        let ctx = KeyContext { org_id: Some(DEFAULT_ORG_ID.to_string()), ..capped_key(&db).await };
        let state = replica(db.clone(), Arc::new(RateLimiter::new())).await;
        let budget = LimitsInput { max_budget_usd: Some(Some(1.0)), ..Default::default() };
        state.db.management().unwrap().save_limits(EntityType::OrgCap, DEFAULT_ORG_ID, Some(DEFAULT_ORG_ID), &budget, None, Utc::now(), None).await.unwrap();
        for (keys, on_its_own_only) in [(Keys::Own, true), (Keys::Either, false), (Keys::Gateways, false)] {
            let asked = Asked { model_id: "mock/image-gen", costs: Some(true), keys };
            let mut guard =
                admit(&state, Some(&ctx), &RequestAttribution::default(), asked).await.unwrap().reserve(&state, Dearest::on(keys, 0.5)).await.unwrap();
            assert_eq!(guard.own_keys_only(), on_its_own_only, "{keys:?}");
            guard.settle(&state, Charge::NOTHING).await;
        }
    }

    /// The operator's budget holds the dearest that may run on the gateway's
    /// keys, and nothing else. Where it doesn't cover that, the others hold what
    /// the org's own keys cost: nothing dearer can be charged.
    #[tokio::test]
    async fn each_budget_holds_what_may_be_charged_to_it() {
        let db = Arc::new(crate::db::sqlite::SqliteDatabase::connect("sqlite::memory:").await.unwrap());
        let state = replica(db.clone(), Arc::new(RateLimiter::new())).await;
        let dearest = Dearest { on_its_own: 0.25, on_the_gateways: 0.5 };
        for (left, dearest, keys, on_the_key, on_the_cap) in [
            (1.0, dearest, Keys::Either, 0.5, 0.5),
            (0.4, dearest, Keys::Either, 0.25, 0.0),
            (0.0, dearest, Keys::Either, 0.25, 0.0),
            (1.0, Dearest { on_its_own: 0.5, on_the_gateways: 0.25 }, Keys::Either, 0.5, 0.25),
            (0.4, Dearest::on(Keys::Own, 0.5), Keys::Own, 0.5, 0.0),
        ] {
            let ctx = KeyContext { org_id: Some(DEFAULT_ORG_ID.to_string()), ..capped_key(&db).await };
            let store = state.db.management().unwrap();
            let budget = LimitsInput { max_budget_usd: Some(Some(left)), ..Default::default() };
            store.save_limits(EntityType::OrgCap, DEFAULT_ORG_ID, Some(DEFAULT_ORG_ID), &budget, None, Utc::now(), None).await.unwrap();
            let asked = Asked { model_id: "mock/image-gen", costs: Some(true), keys };
            let admitted = admit(&state, Some(&ctx), &RequestAttribution::default(), asked).await.unwrap();
            assert_eq!(admitted.own_keys_only(), left == 0.0, "${left}: known before the price is");
            let mut guard = admitted.reserve(&state, dearest).await.unwrap();
            let held = (counted(&db, &ctx).await, spend_of(&db, EntityType::OrgCap, DEFAULT_ORG_ID).await);
            assert_eq!(held, ((on_the_key, on_the_key), on_the_cap), "${left}, {dearest:?}, {keys:?}");
            assert_eq!(guard.own_keys_only(), on_the_cap == 0.0);
            guard.settle(&state, Charge::NOTHING).await;
            assert_eq!((counted(&db, &ctx).await, spend_of(&db, EntityType::OrgCap, DEFAULT_ORG_ID).await), ((0.0, 0.0), 0.0), "and gives it back");
        }
    }

    /// What nobody got and still counts against what the operator lets an org
    /// use is said in the log: every report reads $0 for it. What was delivered
    /// is in the reports, and what came to nothing counts nowhere.
    #[tokio::test]
    async fn what_nobody_got_and_still_counts_is_said_in_the_log() {
        let db = Arc::new(crate::db::sqlite::SqliteDatabase::connect("sqlite::memory:").await.unwrap());
        let state = replica(db.clone(), Arc::new(RateLimiter::new())).await;
        let budget = LimitsInput { max_budget_usd: Some(Some(10.0)), ..Default::default() };
        state.db.management().unwrap().save_limits(EntityType::OrgCap, DEFAULT_ORG_ID, Some(DEFAULT_ORG_ID), &budget, None, Utc::now(), None).await.unwrap();
        let (delivered, on_its_own) = (Charge::of(0.25, true), Charge::of(0.25, false));
        for (came_to, said) in [(delivered.undelivered(), 1), (delivered, 0), (on_its_own.undelivered(), 0), (Charge::NOTHING, 0)] {
            let ctx = KeyContext { org_id: Some(DEFAULT_ORG_ID.to_string()), ..capped_key(&db).await };
            let mut guard = begin(&state, Some(&ctx), &RequestAttribution::default(), "mock/image-gen", 0.25).await.unwrap();
            let lines = crate::util::test_logs::log_lines_of(async { guard.settle(&state, came_to).await }).await;
            let named = lines
                .iter()
                .filter(|line| {
                    line.contains("counts against what the gateway lets this organization use") && line.contains("0.25") && line.contains(DEFAULT_ORG_ID)
                })
                .count();
            assert_eq!(named, said, "{came_to:?}: {lines:#?}");
        }
    }

    /// What a job is charged against reads back from its row, and a server of
    /// the version before reads its part of it: `limits`, whole or not at all,
    /// into the kinds it knows. Its refund would be lost with one it doesn't.
    #[tokio::test]
    async fn the_version_before_reads_whom_a_job_is_charged_to() {
        #[derive(Debug, PartialEq, Deserialize)]
        #[serde(rename_all = "snake_case")]
        enum KindBefore {
            Key,
            Org,
            App,
            Member,
            EndUser,
        }
        #[derive(Debug, PartialEq, Deserialize)]
        struct ChargedBefore {
            entity_type: KindBefore,
            entity_id: String,
        }
        let row = |t, id: &str| {
            let limits = EntityLimits {
                entity_type: t,
                entity_id: id.to_string(),
                ..serde_json::from_value(serde_json::json!({
                    "entity_type": "key", "entity_id": "", "spend_usd": 0.0, "created_at": Utc::now(), "updated_at": Utc::now(),
                }))
                .unwrap()
            };
            Charged { limits, record: None }
        };
        let db = Arc::new(crate::db::sqlite::SqliteDatabase::connect("sqlite::memory:").await.unwrap());
        let mut guard = LimitGuard::new(db, Attribution::default());
        guard.charged = vec![row(EntityType::Key, "k"), row(EntityType::OrgCap, "o"), row(EntityType::EndUser, "o:ann")];
        for gateways_key in [true, false] {
            let billing = guard.billing(Charge::of(0.5, gateways_key));
            let metadata = serde_json::json!({ "billing": billing });
            let mut want = vec![(EntityType::Key, "k"), (EntityType::EndUser, "o:ann")];
            want.extend(gateways_key.then_some((EntityType::OrgCap, "o")));
            assert_eq!(billed(Some(&metadata)).iter().map(|l| (l.entity_type, l.entity_id.as_str())).collect::<Vec<_>>(), want, "{metadata}");
            let before: Vec<ChargedBefore> = serde_json::from_value(billing["limits"].clone()).expect("the version before reads the list whole");
            assert_eq!(
                before,
                [
                    ChargedBefore { entity_type: KindBefore::Key, entity_id: "k".into() },
                    ChargedBefore { entity_type: KindBefore::EndUser, entity_id: "o:ann".into() }
                ]
            );
        }
        let of_before = serde_json::json!({ "billing": { "limits": [{ "entity_type": "org", "entity_id": "o" }] } });
        assert_eq!(billed(Some(&of_before)), [ChargedLimit { entity_type: EntityType::Org, entity_id: "o".into() }]);
        assert_eq!((billed(None), billed(Some(&serde_json::json!({ "billing": {} })))), (vec![], vec![]));
    }

    /// E12: a guard dropped before it was settled (a billed handler that
    /// panicked) gives back what it holds, on the key's quota and on its
    /// limits rows, as `settle(0.0)` would. It used to stay held: nothing else
    /// ever lowers a key's `tokens_used`.
    #[tokio::test]
    async fn an_unsettled_guard_releases_its_reservations_when_dropped() {
        let db = Arc::new(crate::db::sqlite::SqliteDatabase::connect("sqlite::memory:").await.unwrap());
        let ctx = capped_key(&db).await;
        let state = replica(db.clone(), Arc::new(RateLimiter::new())).await;
        let guard = begin(&state, Some(&ctx), &RequestAttribution::default(), "mock/image-gen", 0.5).await.unwrap();
        assert_eq!(counted(&db, &ctx).await, (0.5, 0.5), "the price is reserved");
        drop(guard);
        assert_eq!(counted_once(&db, &ctx, (0.0, 0.0)).await, (0.0, 0.0), "a guard dropped unsettled left USD reserved");
    }

    /// `entity_type`/`id`'s tracked spend, as the store has it now.
    async fn spend_of(db: &crate::db::sqlite::SqliteDatabase, entity_type: EntityType, id: &str) -> f64 {
        use crate::db::DatabaseStore;
        db.management().unwrap().get_limits(entity_type, id).await.unwrap().unwrap().spend_usd
    }

    /// Handlers review #10: a request cut off between two of its reservations
    /// (its task aborted, or the store call it waits on panicked) gives back
    /// what it had already reserved. The guard counted its reservation only
    /// after the last, so dropped before that, it released nothing.
    #[tokio::test]
    async fn a_request_cut_off_between_two_reservations_gives_back_the_first() {
        // On a busy machine both answers can be there at one poll. The request
        // is then let in, and another one tried.
        for _ in 0..20 {
            if cut_off_between_two_reservations().await {
                return;
            }
        }
        panic!("every request was let in before it could be cut off");
    }

    /// Whether the request could be cut off there; what it had reserved is given back when it was.
    async fn cut_off_between_two_reservations() -> bool {
        use crate::db::DatabaseStore;
        let db = Arc::new(crate::db::sqlite::SqliteDatabase::connect("sqlite::memory:").await.unwrap());
        let mut ctx = capped_key(&db).await;
        let app = format!("app-{}", uuid::Uuid::new_v4());
        let now = Utc::now();
        db.management()
            .unwrap()
            .insert_limits(&EntityLimits {
                entity_type: EntityType::App,
                entity_id: app.clone(),
                org_id: None,
                max_budget_usd: None,
                soft_budget_usd: None,
                budget_duration: None,
                spend_usd: 0.0,
                budget_reset_at: None,
                budget_day: None,
                soft_budget_alerted_at: None,
                hard_budget_alerted_at: None,
                allowed_models: None,
                max_parallel_requests: None,
                rpm_limit: None,
                metadata: None,
                follows_default: false,
                created_at: now,
                updated_at: now,
                entity_name: None,
                left_out: Vec::new(),
            })
            .await
            .unwrap();
        ctx.app_id = Some(app.clone());
        let key = ctx.key_id.unwrap().to_string();
        let state = replica(db.clone(), Arc::new(RateLimiter::new())).await;
        let none = RequestAttribution::default();

        // The key is reserved first, then the app. Drive the request one poll
        // at a time, and between polls wait, without polling, for the app's
        // reservation to land: once it has, the request is waiting on that
        // answer, with the key's reservation taken and counted as charged.
        // Once the key's has landed, the wait is long, so no poll can come
        // after the app's answer and let the request go on.
        let mut begun = Box::pin(begin(&state, Some(&ctx), &none, "mock/image-gen", 0.5));
        loop {
            if futures::poll!(begun.as_mut()).is_ready() {
                return false;
            }
            let key_reserved = spend_of(&db, EntityType::Key, &key).await > 0.0;
            let deadline = Instant::now() + Duration::from_millis(if key_reserved { 2000 } else { 20 });
            while spend_of(&db, EntityType::App, &app).await == 0.0 && Instant::now() < deadline {
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
            if spend_of(&db, EntityType::App, &app).await > 0.0 {
                break;
            }
        }
        assert_eq!(counted(&db, &ctx).await, (0.5, 0.5), "the price is reserved on the key");
        drop(begun); // cut off between the two

        // (The app's reservation landed, but its answer never reached the
        // request: its record goes unrenewed, and the sweep gives it back once
        // its lease lapses.)
        assert_eq!(counted_once(&db, &ctx, (0.0, 0.0)).await, (0.0, 0.0), "a request cut off between two reservations left USD reserved on the key");
        true
    }

    /// A settled guard's charge stands when it is dropped: the drop releases
    /// only what was never settled.
    #[tokio::test]
    async fn a_settled_guard_keeps_its_charge_when_dropped() {
        let db = Arc::new(crate::db::sqlite::SqliteDatabase::connect("sqlite::memory:").await.unwrap());
        let ctx = capped_key(&db).await;
        let state = replica(db.clone(), Arc::new(RateLimiter::new())).await;
        let mut guard = begin(&state, Some(&ctx), &RequestAttribution::default(), "mock/image-gen", 0.5).await.unwrap();
        guard.settle(&state, Charge::of(0.3, true)).await;
        drop(guard);
        tokio::time::sleep(Duration::from_millis(100)).await;
        let (quota, spend) = counted(&db, &ctx).await;
        assert!((quota - 0.3).abs() < 1e-9 && (spend - 0.3).abs() < 1e-9, "the settled charge stands: {quota}, {spend}");
    }

    /// Crash safety (migration 030): a request whose process died leaves its
    /// guard neither dropped nor settled. Its reservations are given back by
    /// the sweep once their lease lapsed, each once, though two replicas
    /// sweep at once. They used to stay held until the budget window rolled
    /// (for good, on a key's quota or a lifetime budget). The key and its
    /// limits row start with 1.0 on them, so a reservation given back twice
    /// would show.
    #[tokio::test]
    async fn a_guard_whose_process_died_is_given_back_once_by_the_sweep() {
        use crate::management::reservations::sweep_lapsed;
        let db = Arc::new(crate::db::sqlite::SqliteDatabase::connect("sqlite::memory:").await.unwrap());
        let ctx = capped_key(&db).await;
        let key = ctx.key_id.unwrap().to_string();
        {
            use crate::db::{prelude::*, DatabaseStore};
            db.management().unwrap().charge_limits_spend(EntityType::Key, &key, 1.0).await.unwrap();
            db.atomic_charge_tokens(&ctx.key_id.unwrap(), 1.0).await.unwrap();
        }
        let state = replica(db.clone(), Arc::new(RateLimiter::new())).await;
        let guard = begin(&state, Some(&ctx), &RequestAttribution::default(), "mock/image-gen", 0.5).await.unwrap();
        assert_eq!(counted(&db, &ctx).await, (1.5, 1.5), "the price is reserved");
        // The process died: no drop runs, nothing settles. Two minutes on,
        // the lease has lapsed.
        std::mem::forget(guard);
        crate::management::reservations_tests::lapse_every_reservation(&db).await;
        let _ = tokio::join!(sweep_lapsed(&*db), sweep_lapsed(&*db));
        assert_eq!(counted(&db, &ctx).await, (1.0, 1.0), "the dead request's reservations: 1.5 is never given back, 0.5 is given back twice");
    }

    #[tokio::test]
    async fn a_local_slot_stands_in_when_redis_is_down() {
        let limiter = Arc::new(RateLimiter::with_shared(dead_redis(false).await));
        let db = Arc::new(crate::db::sqlite::SqliteDatabase::connect("sqlite::memory:").await.unwrap());
        let ctx = capped_key(&db).await;
        let state = replica(db, limiter).await;
        let none = RequestAttribution::default();
        let first = begin(&state, Some(&ctx), &none, "mock/image-gen", 0.0).await.unwrap();
        assert_eq!(in_flight(EntityType::Key, &ctx.key_id.unwrap().to_string()), 1);
        let refused = begin(&state, Some(&ctx), &none, "mock/image-gen", 0.0).await.unwrap_err();
        assert_eq!(error_code(refused).await, (StatusCode::TOO_MANY_REQUESTS, "parallel_limit_exceeded".to_string()));
        drop(first);
        assert_eq!(in_flight(EntityType::Key, &ctx.key_id.unwrap().to_string()), 0);
    }
}
