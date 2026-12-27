/// Optional filters for a tenant-scoped audit-log query. Any `None` field is
/// ignored. `from`/`to` bound the `created_at` range (inclusive).
#[derive(Default)]
pub struct TenantAuditFilter<'a> {
    /// One entry, by its id.
    pub id: Option<&'a str>,
    pub actor_key_id: Option<&'a str>,
    /// Who did it, by the label or by the key's id, in any case.
    pub actor: Option<&'a str>,
    pub action: Option<&'a str>,
    pub target_id: Option<&'a str>,
    pub from: Option<chrono::DateTime<chrono::Utc>>,
    pub to: Option<chrono::DateTime<chrono::Utc>>,
}

/// Whose entries an audit-log listing reads
/// ([`AuditStore::list_audit_log_for_tenant_filtered`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuditLogOrg<'a> {
    /// The entries filed under this org: what its members read.
    Org(&'a str),
    /// The entries filed under no org (`org_id` NULL): in hosted mode, the
    /// master key's changes to the gateway and to accounts, which only the
    /// master key reads (`api::audit`).
    NoOrg,
}
