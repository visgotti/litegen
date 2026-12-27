//! The audit log: writing an entry, where it is filed, and who reads it. An
//! org's Owners and Admins (`audit:read`) and its `admin`-scope keys read the
//! entries filed under that org (`GET /v1/audit`). In hosted mode the master
//! key acts in no org: its changes to the gateway and to accounts are filed
//! under no org, and it reads those. In either mode it reads any one org's
//! with `?org_id=`.

use std::sync::Arc;

use tokio::task::JoinHandle;

use crate::api::middleware::{is_platform_admin, AppState, KeyContext, DEFAULT_ORG_ID};
use crate::config::Mode;
use crate::db::{AuditLogOrg, DatabaseStore};
use crate::types::AuditLogEntry;

/// Who did what an entry records.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Actor {
    key_id: Option<String>,
    /// The account behind it.
    user_id: Option<String>,
    pub(crate) label: String,
}

impl Actor {
    /// Whoever sends the request: a person by their email, an API key by its
    /// id, and the master key, as which dev mode acts, as `master-key`.
    pub(crate) fn of<'a>(ctx: impl Into<Option<&'a KeyContext>>) -> Self {
        let ctx = ctx.into();
        let key_id = ctx.and_then(|c| c.key_id).map(|id| id.to_string());
        let person = ctx.and_then(|c| c.user.as_ref());
        let user_id = person.map(|u| u.user_id.clone()).or_else(|| ctx.and_then(|c| c.owner_user_id.clone()));
        let label = person.map(|u| u.email.clone()).or_else(|| key_id.clone()).unwrap_or_else(|| "master-key".to_string());
        Self { key_id, user_id, label }
    }

    /// Litegen itself, which no request names.
    pub(crate) fn system() -> Self {
        Self { key_id: None, user_id: None, label: "system".to_string() }
    }

    /// An account that no request names either: the one a reset link let in, or
    /// one that signs in elsewhere.
    pub(crate) fn account(id: &str, email: &str) -> Self {
        Self { key_id: None, user_id: Some(id.to_string()), label: email.to_string() }
    }
}

/// What a change found and what it left, for its entry, and never a secret:
/// `before` is `None` where there was nothing, `after` where nothing is left.
/// What a change left is one by itself, where what it found isn't recorded.
#[derive(Debug, Default, Clone)]
pub(crate) struct Change {
    pub(crate) before: Option<serde_json::Value>,
    pub(crate) after: Option<serde_json::Value>,
}

impl Change {
    /// One whose entry says only to what it was done: `named` is what that was
    /// called then. The log is read once it is gone, and its id says nothing any
    /// more.
    pub(crate) fn of(named: serde_json::Value) -> Self {
        Self { before: Some(named), after: None }
    }
}

/// The e-mail address of account `id`, for an entry that names it. None when it
/// can't be read, which is no reason to fail the change.
pub(crate) async fn email_of(state: &AppState, id: &str) -> Option<String> {
    let account = state.db.get_user_by_id(id).await.inspect_err(|error| tracing::warn!(%error, user_id = %id, "an audit entry goes without an account's address"));
    account.ok().flatten().map(|account| account.email)
}

/// What a transfer of `org_id` leaves in the log, for `ctx`, who makes it, to
/// `new_owner`: who had it, and who has it. Asked before it happens.
pub(crate) async fn transfer(state: &AppState, ctx: &KeyContext, org_id: &str, new_owner: &str) -> Change {
    let owner = match &ctx.user {
        // Only its Owner may, and the master key.
        Some(owner) => Some(owner.email.clone()),
        None => match state.db.owners_of(org_id).await.ok().and_then(|(owners, _)| owners.into_iter().next()) {
            Some(owner) => email_of(state, &owner).await,
            None => None,
        },
    };
    let entry = |email| Some(serde_json::json!({ "owner": email }));
    Change { before: entry(owner), after: entry(email_of(state, new_owner).await) }
}

impl From<Option<serde_json::Value>> for Change {
    fn from(after: Option<serde_json::Value>) -> Self {
        Self { before: None, after }
    }
}

/// An entry as every writer builds one: a fresh id, the time now, and what is
/// given. `org_id` is the org it is filed under ([`audit_org`] says which).
pub(crate) fn entry(
    actor: Actor,
    org_id: Option<String>,
    action: &str,
    target_type: &str,
    target_id: &str,
    change: impl Into<Change>,
) -> AuditLogEntry {
    let Change { before, after } = change.into();
    AuditLogEntry {
        id: format!("audit-{}", uuid::Uuid::new_v4()),
        actor_key_id: actor.key_id,
        actor_user_id: actor.user_id,
        actor_label: actor.label,
        action: action.to_string(),
        target_type: target_type.to_string(),
        target_id: target_id.to_string(),
        before_json: before.map(|v| v.to_string()),
        after_json: after.map(|v| v.to_string()),
        created_at: chrono::Utc::now(),
        org_id,
        left_out: Vec::new(),
    }
}

/// Write `entries`, each on its own, on a task that no client hanging up
/// stops and a stop of the server waits for. One that can't be written is
/// logged, with what it recorded, and stops neither the others nor the
/// request. Await the handle to answer once they are in.
pub(crate) fn record(db: Arc<dyn DatabaseStore>, entries: Vec<AuditLogEntry>) -> JoinHandle<()> {
    crate::shutdown::spawn_tracked(async move {
        for e in &entries {
            if let Err(error) = db.insert_audit_log(e).await {
                tracing::warn!(%error, action = %e.action, target_type = %e.target_type, target_id = %e.target_id, actor = %e.actor_label, "an audit entry was not written");
            }
        }
    })
}

/// Record what `ctx` changed, without waiting for it. The entry is filed under
/// `org_id`, the org of what changed, else under the caller's; with neither, as
/// [`audit_org`] says.
pub(crate) fn audit<'a>(
    state: &AppState,
    ctx: impl Into<Option<&'a KeyContext>>,
    org_id: Option<&str>,
    action: &str,
    target_type: &str,
    target_id: &str,
    change: impl Into<Change>,
) {
    let ctx = ctx.into();
    let org = audit_org(state.mode, org_id.map(str::to_string).or_else(|| ctx.and_then(|c| c.org_id.clone())));
    record(state.db.clone(), vec![entry(Actor::of(ctx), org, action, target_type, target_id, change)]);
}

/// The org an audit entry is filed under, given `org`: the one whose object
/// the action changed, else the one the caller acts in. Without one,
/// single-tenant mode files it under the default org, the deployment's own,
/// whose Owners and Admins are the operator's people. Hosted mode files it
/// under no org: there the master key acts in none, and the default org's
/// members must not read the operator's changes to the gateway and to
/// accounts (item 11, 2026-11-15).
pub(crate) fn audit_org(mode: Mode, org: Option<String>) -> Option<String> {
    match mode {
        Mode::SingleTenant => org.or_else(|| Some(DEFAULT_ORG_ID.to_string())),
        Mode::Hosted => org,
    }
}

/// Whose entries `ctx` reads at `GET /v1/audit`, given its `org_id` query
/// parameter: the platform admin (the master key) reads any org it names, as
/// the spend endpoints have it; anyone else only the org they act in, which
/// `org_id` may name. Without `org_id`, the org `ctx` acts in; in hosted mode
/// the master key acts in none and reads the entries filed under no org.
pub(crate) fn readable_audit_org<'a>(mode: Mode, ctx: &'a KeyContext, org_id: Option<&'a str>) -> Result<AuditLogOrg<'a>, AuditRefusal> {
    match (org_id.filter(|o| !o.is_empty()), ctx.org_id.as_deref()) {
        (Some(named), _) if is_platform_admin(ctx) => Ok(AuditLogOrg::Org(named)),
        (Some(named), Some(own)) if named == own => Ok(AuditLogOrg::Org(own)),
        (Some(_), _) => Err(AuditRefusal::OtherOrg),
        (None, Some(own)) => Ok(AuditLogOrg::Org(own)),
        (None, None) if mode == Mode::Hosted && is_platform_admin(ctx) => Ok(AuditLogOrg::NoOrg),
        (None, None) => Err(AuditRefusal::NoOrg),
    }
}

/// Why [`readable_audit_org`] refused (both 403).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AuditRefusal {
    /// The caller acts in no org.
    NoOrg,
    /// `org_id` names an org other than the caller's own.
    OtherOrg,
}

/// The actions versions before 2026-11-15 filed under the default org when
/// the hosted master key took them, although they concern no org: its
/// changes to the gateway (`/v1/admin/*`) and to accounts (`/v1/users`). In
/// hosted mode no one else takes them.
const MASTER_KEY_NO_ORG_ACTIONS: [&str; 14] = [
    "model.create",
    "model.update",
    "model.disable",
    "model.enable",
    "model.delete",
    "provider.configure",
    "provider.reset",
    "routes.update",
    "routes.reset",
    "links.revoke",
    "settings.update",
    "user.update",
    "user.delete",
    "system.transfer_owner",
];

/// Hosted mode, at every start (`main.rs`): versions before 2026-11-15 filed
/// the master key's changes to the gateway and to accounts under the default
/// org, whose Owners and Admins read them. They move to no org, where only
/// the master key reads them. Its entries about an org's object (a budget, a
/// key, an end user, an invitation) were filed under that org and stay.
/// Single-tenant mode moves nothing: there the default org is the
/// deployment's. Returns how many moved; once none are left, a start moves
/// none.
pub async fn move_operator_entries_out_of_the_default_org(db: &dyn DatabaseStore, mode: Mode) -> Result<u64, sqlx::Error> {
    match mode {
        Mode::Hosted => db.move_master_key_audit_entries_to_no_org(DEFAULT_ORG_ID, &MASTER_KEY_NO_ORG_ACTIONS).await,
        Mode::SingleTenant => Ok(0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::prelude::*;

    #[test]
    fn an_entry_without_an_org_is_filed_under_the_default_org_only_in_single_tenant_mode() {
        assert_eq!(audit_org(Mode::SingleTenant, None).as_deref(), Some(DEFAULT_ORG_ID));
        assert_eq!(audit_org(Mode::Hosted, None), None, "hosted: filed under no org");
        for mode in [Mode::SingleTenant, Mode::Hosted] {
            assert_eq!(audit_org(mode, Some("org-b".into())).as_deref(), Some("org-b"), "{mode:?}: the org it names");
        }
    }

    /// Every entry goes through one writer, and one that can't be written
    /// keeps none of the others from it.
    #[tokio::test]
    async fn an_entry_that_cannot_be_written_stops_no_other() {
        use crate::db::sqlite::SqliteDatabase;
        let db = Arc::new(SqliteDatabase::connect("sqlite::memory:").await.unwrap());
        sqlx::query("INSERT INTO users (id, email, role) VALUES ('u', 'ann@example.com', 'member')").execute(db.pool()).await.unwrap();
        let first = entry(Actor::system(), None, "budget.soft_limit_reached", "key_limits", "k", None);
        // The same id again: the database refuses it.
        let again = AuditLogEntry { action: "refused".into(), ..first.clone() };
        let last = entry(Actor::account("u", "ann@example.com"), None, "user.password_reset", "user", "u", Some(serde_json::json!({ "reactivated": false })));
        record(db.clone(), vec![first, again, last]).await.unwrap();
        let entries = db.audit_log(DEFAULT_ORG_ID).await;
        let mut written: Vec<_> = entries.iter().map(|e| (e.action.as_str(), e.actor_label.as_str(), e.after_json.as_deref())).collect();
        written.sort();
        assert_eq!(written, [("budget.soft_limit_reached", "system", None), ("user.password_reset", "ann@example.com", Some(r#"{"reactivated":false}"#))]);
    }

    /// The start-up step: in hosted mode the master key's entries about the
    /// gateway and accounts leave the default org, and its entries about an
    /// org's object stay there; single-tenant mode moves nothing.
    #[tokio::test]
    async fn at_start_hosted_mode_moves_the_master_keys_gateway_and_account_entries_out_of_the_default_org() {
        use crate::db::sqlite::SqliteDatabase;
        use crate::types::AuditLogEntry;
        let entry = |action: &str, target_type: &str| AuditLogEntry {
            id: format!("audit-{action}"),
            actor_key_id: None,
            actor_user_id: None,
            actor_label: "master-key".to_string(),
            action: action.to_string(),
            target_type: target_type.to_string(),
            target_id: "t".to_string(),
            before_json: None,
            after_json: None,
            created_at: chrono::Utc::now(),
            org_id: Some(DEFAULT_ORG_ID.to_string()),
            left_out: Vec::new(),
        };
        let gateway_and_accounts = [
            ("model.create", "model"),
            ("provider.configure", "provider"),
            ("routes.update", "routes"),
            ("settings.update", "settings"),
            ("links.revoke", "settings"),
            ("user.update", "user"),
            ("system.transfer_owner", "user"),
        ];
        let an_orgs_objects = [
            ("limits.update", "org_limits"),
            ("key.block", "api_key"),
            ("end_user.create", "end_user"),
            ("invitation.create", "invitation"),
            ("org.member.remove", "membership"),
        ];
        for (mode, moved) in [(Mode::SingleTenant, 0), (Mode::Hosted, gateway_and_accounts.len() as u64)] {
            let db = SqliteDatabase::connect("sqlite::memory:").await.unwrap();
            for (action, target_type) in gateway_and_accounts.iter().chain(&an_orgs_objects) {
                db.insert_audit_log(&entry(action, target_type)).await.unwrap();
            }
            assert_eq!(move_operator_entries_out_of_the_default_org(&db, mode).await.unwrap(), moved, "{mode:?}");
            let entries = db.audit_log(DEFAULT_ORG_ID).await;
            assert_eq!(entries.len(), gateway_and_accounts.len() + an_orgs_objects.len());
            for e in entries {
                let leaves = mode == Mode::Hosted && gateway_and_accounts.iter().any(|(action, _)| *action == e.action);
                assert_eq!(e.org_id.is_none(), leaves, "{mode:?} {}", e.action);
            }
        }
    }
}
