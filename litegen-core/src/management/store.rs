//! Persistence for the management API.
//!
//! A separate trait from [`DatabaseStore`](crate::db::DatabaseStore) so the
//! dozens of test doubles that implement that trait keep compiling: a store
//! that supports management returns `Some(self)` from
//! `DatabaseStore::management`, everything else returns `None` and the
//! management endpoints answer 501.

use async_trait::async_trait;
use chrono::{DateTime, Utc};

use super::budget::DefaultBudget;
use super::types::*;
use crate::db::{KeyRefusal, KeyWriter};

/// The most groups a spend report lists.
pub const MAX_SPEND_GROUPS: usize = 1000;

/// Which of a limits row's two budgets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BudgetKind {
    /// `soft_budget_usd`: reaching it alerts.
    Soft,
    /// `max_budget_usd`: what would pass it is refused, and reaching it alerts.
    Hard,
}

#[async_trait]
pub trait ManagementStore: Send + Sync {
    // ─── Limits ─────────────────────────────────────────────────────────
    async fn get_limits(&self, entity_type: EntityType, entity_id: &str) -> Result<Option<EntityLimits>, sqlx::Error>;
    /// The row that each `of` these has, in their order.
    async fn limits_of_each(&self, of: &[(EntityType, String)]) -> Result<Vec<Option<EntityLimits>>, sqlx::Error>;
    /// A page of the limits rows, newest first, optionally narrowed to one org
    /// and/or entity type, and how many there are on every page together. Rows
    /// that follow the gateway's default are left out for the kinds that have
    /// none now (`without_default`): they hold nobody. What is large is left
    /// out of its row ([`crate::db::listed`]), in every list here.
    async fn list_limits(
        &self,
        org_id: Option<&str>,
        entity_type: Option<EntityType>,
        without_default: &[EntityType],
        page: u32,
        per_page: u32,
    ) -> Result<(Vec<EntityLimits>, u64), sqlx::Error>;
    /// The limits rows these entities have.
    async fn limits_of(&self, entity_type: EntityType, entity_ids: &[String]) -> Result<Vec<EntityLimits>, sqlx::Error>;
    /// A page of the gateway's organizations, `(id, name)`, newest first, and
    /// how many there are. `q`: only those that have this in their name, or
    /// whose id begins with it, in any case. `unless_empty` names one that isn't
    /// among them while nobody belongs to it.
    async fn list_organizations(
        &self,
        q: Option<&str>,
        unless_empty: Option<&str>,
        page: u32,
        per_page: u32,
    ) -> Result<(Vec<(String, crate::db::Listed<String>)>, u64), sqlx::Error>;
    /// Save a row's configuration, and answer the row, which follows no default
    /// from then on. What it counts (its spend, its window, its alerts) moves
    /// while a caller edits it, so none of that is written from a copy: a row
    /// that is new, or whose `budget_duration` changes, starts a window with
    /// nothing spent, ending at `reset_at`; any other keeps its own.
    ///
    /// Of a key's limits this says who changes them (`by`), here and in the two
    /// below: what somebody else set, the person the key belongs to doesn't
    /// loosen ([`super::set_by_others`]).
    #[allow(clippy::too_many_arguments)]
    async fn save_limits(
        &self,
        entity_type: EntityType,
        entity_id: &str,
        org_id: Option<&str>,
        input: &LimitsInput,
        reset_at: Option<DateTime<Utc>>,
        at: DateTime<Utc>,
        by: Option<KeyWriter<'_>>,
    ) -> Result<EntityLimits, KeyRefusal>;
    /// Add a row as given, unless the entity has one. Whether it did.
    async fn insert_limits(&self, limits: &EntityLimits) -> Result<bool, sqlx::Error>;
    /// Give an entity of `org_id` the gateway's `default` as its budget: a row
    /// of its own that follows it, with nothing spent, or the one it has that
    /// follows it, which keeps its spend. A window of another length ends at
    /// `reset_at`. The row as it is then; `None`, with nothing written, when
    /// the entity has limits of its own or the org is gone.
    async fn follow_default(
        &self,
        entity_type: EntityType,
        entity_id: &str,
        org_id: &str,
        default: &DefaultBudget,
        reset_at: Option<DateTime<Utc>>,
        at: DateTime<Utc>,
    ) -> Result<Option<EntityLimits>, sqlx::Error>;
    /// Start a row's window anew, with nothing spent, ending at `reset_at`,
    /// while its `budget_duration` is still the one `reset_at` was worked out
    /// from. The row as it is then; `None` when that wrote nothing.
    async fn restart_limits(
        &self,
        entity_type: EntityType,
        entity_id: &str,
        budget_duration: Option<&str>,
        reset_at: Option<DateTime<Utc>>,
        at: DateTime<Utc>,
        by: Option<KeyWriter<'_>>,
    ) -> Result<Option<EntityLimits>, KeyRefusal>;
    async fn delete_limits(&self, entity_type: EntityType, entity_id: &str, by: Option<KeyWriter<'_>>) -> Result<bool, KeyRefusal>;
    /// Start a new window: zero spend, clear its alerts, set the next reset and
    /// the day of the month it goes by. Conditional on the row still having `expected_reset_at`, so two callers
    /// that both saw the lapsed window reset it exactly once.
    async fn roll_limits_window(
        &self,
        entity_type: EntityType,
        entity_id: &str,
        expected_reset_at: Option<DateTime<Utc>>,
        next_reset_at: Option<DateTime<Utc>>,
        day: Option<u32>,
    ) -> Result<bool, sqlx::Error>;
    /// Atomically add `amount` to spend unless that would pass the hard cap.
    /// False when the cap would be exceeded or the row does not exist.
    async fn reserve_limits_spend(&self, entity_type: EntityType, entity_id: &str, amount: f64) -> Result<bool, sqlx::Error>;
    /// Add `delta` (negative refunds) to spend, unconditionally; returns the new spend.
    async fn charge_limits_spend(&self, entity_type: EntityType, entity_id: &str, delta: f64) -> Result<Option<f64>, sqlx::Error>;
    /// Record that this window's soft (or hard) budget was alerted on. False
    /// if it already was.
    async fn mark_budget_alerted(&self, entity_type: EntityType, entity_id: &str, budget: BudgetKind, at: DateTime<Utc>) -> Result<bool, sqlx::Error>;

    // ─── End users ──────────────────────────────────────────────────────
    async fn get_end_user(&self, org_id: &str, end_user_id: &str) -> Result<Option<EndUser>, sqlx::Error>;
    /// A page of an org's end users, newest first, and how many it has.
    async fn list_end_users(&self, org_id: &str, page: u32, per_page: u32) -> Result<(Vec<EndUser>, u64), sqlx::Error>;
    /// Add an end user, unless the org has one with its id. Whether it did.
    async fn insert_end_user(&self, end_user: &EndUser) -> Result<bool, sqlx::Error>;
    /// Change the fields `change` names, and only those: another caller may be
    /// changing the others. The end user as it is then, if there is one.
    async fn update_end_user(&self, org_id: &str, end_user_id: &str, change: &UpdateEndUserRequest, at: DateTime<Utc>) -> Result<Option<EndUser>, sqlx::Error>;
    /// Block an end user or let it back in. One never seen is registered, so
    /// it is refused from its first request.
    async fn set_end_user_blocked(&self, org_id: &str, end_user_id: &str, blocked: bool, at: DateTime<Utc>) -> Result<EndUser, sqlx::Error>;
    async fn delete_end_user(&self, org_id: &str, end_user_id: &str) -> Result<bool, sqlx::Error>;
    /// Create the end user on first sight, else bump `last_seen_at`.
    async fn touch_end_user(&self, org_id: &str, end_user_id: &str, at: DateTime<Utc>) -> Result<(), sqlx::Error>;

    // ─── Spend ──────────────────────────────────────────────────────────
    /// Spend by group: at most [`MAX_SPEND_GROUPS`], and whether there are
    /// more. Hours and days run oldest first, and keep the latest; other
    /// groups run dearest first, and keep the dearest. What deleted applications
    /// came to is in them: by something that isn't known of those any more, as a
    /// row of its own ([`SpendReportRow::deleted`]).
    async fn spend_report(&self, filter: &SpendFilter, group_by: SpendGroupBy) -> Result<(Vec<SpendReportRow>, bool), sqlx::Error>;
    /// How many requests a filter covers, and what they cost together.
    async fn spend_totals(&self, filter: &SpendFilter) -> Result<(u64, f64), sqlx::Error>;
    /// The requests a filter covers, the newest first, and how many there are.
    /// With `errors_of`, only that person's say why they failed: the ones they
    /// made signed in, or with an API key they own.
    async fn spend_logs(&self, filter: &SpendFilter, errors_of: Option<&str>, page: u32, per_page: u32) -> Result<(Vec<SpendLogEntry>, u64), sqlx::Error>;

    // ─── Runtime models ─────────────────────────────────────────────────
    async fn list_runtime_models(&self) -> Result<Vec<StoredRuntimeModel>, sqlx::Error>;
    async fn upsert_runtime_model(&self, id: &str, schema_json: &str, updated_by: Option<&str>) -> Result<(), sqlx::Error>;
    async fn delete_runtime_model(&self, id: &str) -> Result<bool, sqlx::Error>;
    /// Every model id with an explicit state, as (id, disabled).
    async fn list_model_states(&self) -> Result<Vec<(String, bool)>, sqlx::Error>;
    async fn set_model_state(&self, model_id: &str, disabled: bool) -> Result<(), sqlx::Error>;

    // ─── Provider configs ───────────────────────────────────────────────
    async fn list_provider_configs(&self) -> Result<Vec<StoredProviderConfig>, sqlx::Error>;
    async fn get_provider_config(&self, provider: &str) -> Result<Option<StoredProviderConfig>, sqlx::Error>;
    async fn upsert_provider_config(&self, config: &StoredProviderConfig) -> Result<(), sqlx::Error>;
    /// Write `sealed`'s ciphertext, nonce and settings_json over the row of
    /// `read`'s provider, only while that row still holds what `read` holds
    /// there, so a save that landed since is not undone. `updated_at` stays.
    /// Whether it wrote.
    async fn reseal_provider_config(&self, read: &StoredProviderConfig, sealed: &StoredProviderConfig) -> Result<bool, sqlx::Error>;
    async fn delete_provider_config(&self, provider: &str) -> Result<bool, sqlx::Error>;

    // ─── Gateway settings ───────────────────────────────────────────────
    async fn get_setting(&self, key: &str) -> Result<Option<String>, sqlx::Error>;
    async fn set_setting(&self, key: &str, value_json: &str) -> Result<(), sqlx::Error>;
    async fn delete_setting(&self, key: &str) -> Result<bool, sqlx::Error>;
}
