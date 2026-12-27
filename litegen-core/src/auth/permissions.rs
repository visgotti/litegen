use crate::types::Role;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Permission {
    UserReadSelf,
    UserReadAny,
    UserWriteAny,
    UserDeleteAny,
    KeyReadOwn,
    KeyReadAny,
    KeyWriteOwn,
    KeyWriteAny,
    KeyDeleteOwn,
    KeyDeleteAny,
    KeyTestWebhookOwn,
    KeyTestWebhookAny,
    GenerationCreate,
    GenerationReadOwn,
    GenerationReadAny,
    GenerationCancelOwn,
    GenerationCancelAny,
    GenerationDeleteOwn,
    GenerationDeleteAny,
    AuditRead,
    CacheClear,
    SystemConfig,
    SystemTransferOwner,
    InvitationSend,
    InvitationRevoke,
    SessionRevokeOwn,
    SessionRevokeAny,
    // ─── Per-organization (membership-scoped) ───────────────────────────
    OrgRead,
    OrgWrite,
    OrgDelete,
    OrgTransferOwner,
    AppRead,
    AppWrite,
    AppDelete,
    MemberRead,
    MemberInvite,
    MemberWrite,
    MemberRemove,
    ProviderCredRead,
    ProviderCredWrite,
    ProviderCredDelete,
    StorageCredRead,
    StorageCredWrite,
    StorageCredDelete,
}

impl Permission {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::UserReadSelf => "user:read:self",
            Self::UserReadAny => "user:read:any",
            Self::UserWriteAny => "user:write:any",
            Self::UserDeleteAny => "user:delete:any",
            Self::KeyReadOwn => "key:read:own",
            Self::KeyReadAny => "key:read:any",
            Self::KeyWriteOwn => "key:write:own",
            Self::KeyWriteAny => "key:write:any",
            Self::KeyDeleteOwn => "key:delete:own",
            Self::KeyDeleteAny => "key:delete:any",
            Self::KeyTestWebhookOwn => "key:test_webhook:own",
            Self::KeyTestWebhookAny => "key:test_webhook:any",
            Self::GenerationCreate => "generation:create",
            Self::GenerationReadOwn => "generation:read:own",
            Self::GenerationReadAny => "generation:read:any",
            Self::GenerationCancelOwn => "generation:cancel:own",
            Self::GenerationCancelAny => "generation:cancel:any",
            Self::GenerationDeleteOwn => "generation:delete:own",
            Self::GenerationDeleteAny => "generation:delete:any",
            Self::AuditRead => "audit:read",
            Self::CacheClear => "cache:clear",
            Self::SystemConfig => "system:config",
            Self::SystemTransferOwner => "system:transfer_owner",
            Self::InvitationSend => "invitation:send",
            Self::InvitationRevoke => "invitation:revoke",
            Self::SessionRevokeOwn => "session:revoke:own",
            Self::SessionRevokeAny => "session:revoke:any",
            Self::OrgRead => "org:read",
            Self::OrgWrite => "org:write",
            Self::OrgDelete => "org:delete",
            Self::OrgTransferOwner => "org:transfer_owner",
            Self::AppRead => "app:read",
            Self::AppWrite => "app:write",
            Self::AppDelete => "app:delete",
            Self::MemberRead => "member:read",
            Self::MemberInvite => "member:invite",
            Self::MemberWrite => "member:write",
            Self::MemberRemove => "member:remove",
            Self::ProviderCredRead => "provider_cred:read",
            Self::ProviderCredWrite => "provider_cred:write",
            Self::ProviderCredDelete => "provider_cred:delete",
            Self::StorageCredRead => "storage_cred:read",
            Self::StorageCredWrite => "storage_cred:write",
            Self::StorageCredDelete => "storage_cred:delete",
        }
    }

    /// The deployment's own permissions rather than an organization's: the
    /// gateway's settings, the users table, handing the deployment over and
    /// the cache. A role holds them only where the deployment's authority
    /// lives (`api::middleware::person_holds`): in single-tenant mode acting
    /// in the default org, and in hosted mode nowhere (they are the master
    /// key's).
    pub fn is_deployment_wide(self) -> bool {
        matches!(
            self,
            Self::SystemConfig | Self::SystemTransferOwner | Self::UserReadAny | Self::UserWriteAny | Self::UserDeleteAny | Self::CacheClear
        )
    }
}

pub fn permissions_for(role: Role) -> &'static [Permission] {
    use Permission::*;
    match role {
        Role::Owner => &[
            UserReadSelf,
            UserReadAny,
            UserWriteAny,
            UserDeleteAny,
            KeyReadOwn,
            KeyReadAny,
            KeyWriteOwn,
            KeyWriteAny,
            KeyDeleteOwn,
            KeyDeleteAny,
            KeyTestWebhookOwn,
            KeyTestWebhookAny,
            GenerationCreate,
            GenerationReadOwn,
            GenerationReadAny,
            GenerationCancelOwn,
            GenerationCancelAny,
            GenerationDeleteOwn,
            GenerationDeleteAny,
            AuditRead,
            CacheClear,
            SystemConfig,
            SystemTransferOwner,
            InvitationSend,
            InvitationRevoke,
            SessionRevokeOwn,
            SessionRevokeAny,
            OrgRead,
            OrgWrite,
            OrgDelete,
            OrgTransferOwner,
            AppRead,
            AppWrite,
            AppDelete,
            MemberRead,
            MemberInvite,
            MemberWrite,
            MemberRemove,
            ProviderCredRead,
            ProviderCredWrite,
            ProviderCredDelete,
            StorageCredRead,
            StorageCredWrite,
            StorageCredDelete,
        ],
        Role::Admin => &[
            UserReadSelf,
            UserReadAny,
            UserWriteAny,
            UserDeleteAny,
            KeyReadOwn,
            KeyReadAny,
            KeyWriteOwn,
            KeyWriteAny,
            KeyDeleteOwn,
            KeyDeleteAny,
            KeyTestWebhookOwn,
            KeyTestWebhookAny,
            GenerationCreate,
            GenerationReadOwn,
            GenerationReadAny,
            GenerationCancelOwn,
            GenerationCancelAny,
            GenerationDeleteOwn,
            GenerationDeleteAny,
            AuditRead,
            CacheClear,
            SystemConfig,
            InvitationSend,
            InvitationRevoke,
            SessionRevokeOwn,
            SessionRevokeAny,
            // Admin gets every per-org permission EXCEPT org delete + transfer-owner.
            OrgRead,
            OrgWrite,
            AppRead,
            AppWrite,
            AppDelete,
            MemberRead,
            MemberInvite,
            MemberWrite,
            MemberRemove,
            ProviderCredRead,
            ProviderCredWrite,
            ProviderCredDelete,
            StorageCredRead,
            StorageCredWrite,
            StorageCredDelete,
        ],
        // README's roles table is the contract (review 2026-11-11): a Member
        // manages their own keys, creates generations and views their own
        // logs. An app's budgets, limits, model access and settings, its
        // storage and access settings, and the org's vendor credentials are an
        // Owner's or Admin's (this reverses the 2026-06-04 BYO design's grants).
        Role::Member => &[
            UserReadSelf,
            KeyReadOwn,
            KeyWriteOwn,
            KeyDeleteOwn,
            KeyTestWebhookOwn,
            GenerationCreate,
            GenerationReadOwn,
            GenerationCancelOwn,
            GenerationDeleteOwn,
            SessionRevokeOwn,
            OrgRead,
            AppRead,
            MemberRead,
            ProviderCredRead,
            StorageCredRead,
        ],
        // Read-only: "cannot create or mutate" (README).
        Role::Viewer => &[
            UserReadSelf,
            KeyReadOwn,
            GenerationReadOwn,
            SessionRevokeOwn,
            OrgRead,
            AppRead,
            MemberRead,
            ProviderCredRead,
            StorageCredRead,
        ],
    }
}

pub fn role_has(role: Role, perm: Permission) -> bool {
    permissions_for(role).contains(&perm)
}

/// Whether `a` stands above `b`: Owner, then Admin, Member, Viewer. A person
/// changes only roles below their own, and to roles below their own, and
/// issues reset links only for accounts below them (review A1, A2).
pub fn outranks(a: Role, b: Role) -> bool {
    fn standing(role: Role) -> u8 {
        match role {
            Role::Owner => 3,
            Role::Admin => 2,
            Role::Member => 1,
            Role::Viewer => 0,
        }
    }
    standing(a) > standing(b)
}

/// Whether someone whose role in an org is `mine` may act there on someone whose role is, or would be, `theirs`: change
/// it, remove them, invite to it. They hold `member:write` and stand above it. The handlers ask this, the writes ask it
/// again where it could have changed, and `GET /v1/auth/me` lists what it allows.
pub fn may_act_on(mine: Role, theirs: Role) -> bool {
    role_has(mine, Permission::MemberWrite) && outranks(mine, theirs)
}

/// Whether `role` may send invitations (`member:invite`, `invitation:send`). Someone moved to one that may not loses the
/// pending ones they sent.
pub fn role_may_invite(role: Role) -> bool {
    role_has(role, Permission::MemberInvite) || role_has(role, Permission::InvitationSend)
}

/// Whether the person who issued a reset link may still issue it now, as
/// `POST /v1/users/{id}/password-reset` decided at issue (review round 4,
/// findings 4 and 5); confirming checks it inside its transaction. The
/// issuer must be active and, in every org the account belongs to, hold
/// `member:write` with a role above the account's. For a deactivated account
/// (confirming reactivates it), the issuer must also be allowed to reactivate
/// it: in hosted mode no person is (the master key's links carry no issuer),
/// and in single-tenant mode one holding `user:write:any` in `default_org`
/// above the account's role there, if it has one. Roles are `(org, role)`.
pub fn issuer_may_still_issue(
    issuer_active: bool,
    issuer_roles: &[(String, Role)],
    account_roles: &[(String, Role)],
    account_active: bool,
    mode: crate::config::Mode,
    default_org: &str,
) -> bool {
    let role_in = |roles: &[(String, Role)], org: &str| roles.iter().find(|(o, _)| o == org).map(|(_, r)| *r);
    if !issuer_active || account_roles.is_empty() {
        return false;
    }
    let outranks_everywhere = account_roles.iter().all(|(org, theirs)| {
        role_in(issuer_roles, org).is_some_and(|mine| may_act_on(mine, *theirs))
    });
    if !outranks_everywhere {
        return false;
    }
    if account_active {
        return true;
    }
    match mode {
        crate::config::Mode::Hosted => false,
        crate::config::Mode::SingleTenant => match role_in(issuer_roles, default_org) {
            Some(mine) if role_has(mine, Permission::UserWriteAny) => role_in(account_roles, default_org).is_none_or(|theirs| outranks(mine, theirs)),
            _ => false,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owner_has_transfer_owner() {
        assert!(role_has(Role::Owner, Permission::SystemTransferOwner));
    }

    #[test]
    fn admin_does_not_have_transfer_owner() {
        assert!(!role_has(Role::Admin, Permission::SystemTransferOwner));
    }

    #[test]
    fn viewer_cannot_write_keys() {
        assert!(!role_has(Role::Viewer, Permission::KeyWriteOwn));
    }

    #[test]
    fn member_can_test_own_webhook_but_not_any() {
        assert!(role_has(Role::Member, Permission::KeyTestWebhookOwn));
        assert!(!role_has(Role::Member, Permission::KeyTestWebhookAny));
    }

    #[test]
    fn member_cannot_delete_org() {
        assert!(role_has(Role::Member, Permission::OrgRead));
        assert!(!role_has(Role::Member, Permission::OrgDelete));
        assert!(!role_has(Role::Member, Permission::OrgWrite));
    }

    #[test]
    fn viewer_cannot_write_app() {
        assert!(role_has(Role::Viewer, Permission::AppRead));
        assert!(!role_has(Role::Viewer, Permission::AppWrite));
        assert!(!role_has(Role::Viewer, Permission::ProviderCredWrite));
    }

    #[test]
    fn admin_cannot_transfer_owner() {
        assert!(role_has(Role::Admin, Permission::OrgWrite));
        assert!(!role_has(Role::Admin, Permission::OrgTransferOwner));
        assert!(!role_has(Role::Admin, Permission::OrgDelete));
    }

    /// Review 2026-11-11 SEC-STORAGECRED: an app's storage and access settings
    /// are an Owner's or Admin's (`docs/storage-access.md`, README roles).
    #[test]
    fn storage_settings_are_owner_and_admin_only() {
        use Permission::*;
        for r in [Role::Owner, Role::Admin] {
            assert!(role_has(r, StorageCredRead));
            assert!(role_has(r, StorageCredWrite));
            assert!(role_has(r, StorageCredDelete));
        }
        for r in [Role::Member, Role::Viewer] {
            assert!(role_has(r, StorageCredRead), "{r:?} reads them");
            assert!(!role_has(r, StorageCredWrite), "{r:?} may not change them");
            assert!(!role_has(r, StorageCredDelete), "{r:?} may not delete them");
        }
        assert_eq!(StorageCredRead.as_str(), "storage_cred:read");
        assert_eq!(StorageCredWrite.as_str(), "storage_cred:write");
        assert_eq!(StorageCredDelete.as_str(), "storage_cred:delete");
    }

    /// Review 2026-11-11 NEW 1–2, the user's decision to match the README: a
    /// Member manages their own keys, creates generations and views their own
    /// logs. An app's budgets, limits, model access and settings, and the
    /// org's vendor credentials, are an Owner's or Admin's.
    #[test]
    fn members_hold_no_app_or_vendor_credential_writes() {
        use Permission::*;
        for p in [AppWrite, ProviderCredWrite, ProviderCredDelete, StorageCredWrite] {
            assert!(!role_has(Role::Member, p), "a member holds {p:?}");
            assert!(role_has(Role::Admin, p) && role_has(Role::Owner, p), "{p:?} stays an Owner's and Admin's");
        }
        for p in [KeyReadOwn, KeyWriteOwn, KeyDeleteOwn, GenerationCreate, GenerationReadOwn, AppRead, ProviderCredRead] {
            assert!(role_has(Role::Member, p), "a member keeps {p:?}");
        }
    }

    /// Review 2026-11-11 NEW 3: a Viewer "cannot create or mutate" (README).
    #[test]
    fn viewers_cannot_create_generations() {
        assert!(!role_has(Role::Viewer, Permission::GenerationCreate));
        assert!(role_has(Role::Viewer, Permission::GenerationReadOwn), "a viewer still reads their own");
        for r in [Role::Owner, Role::Admin, Role::Member] {
            assert!(role_has(r, Permission::GenerationCreate), "{r:?} creates generations");
        }
    }

    /// FU-ME: the deployment's own permissions, which a role holds only from
    /// a single-tenant deployment's default org (`person_holds`, and what
    /// `GET /v1/auth/me` serves). Pinned, so moving one in or out is a
    /// decision: out, and an Owner of a side org would manage the users
    /// table; in, and every org but the default would lose it.
    #[test]
    fn the_deployments_own_permissions_are_the_gateway_the_users_and_the_cache() {
        let own: Vec<&str> = permissions_for(Role::Owner).iter().filter(|p| p.is_deployment_wide()).map(|p| p.as_str()).collect();
        assert_eq!(own, ["user:read:any", "user:write:any", "user:delete:any", "cache:clear", "system:config", "system:transfer_owner"]);
    }

    #[test]
    fn owner_has_all_org_perms() {
        for p in [
            Permission::OrgRead,
            Permission::OrgWrite,
            Permission::OrgDelete,
            Permission::OrgTransferOwner,
            Permission::AppRead,
            Permission::AppWrite,
            Permission::AppDelete,
            Permission::MemberRead,
            Permission::MemberInvite,
            Permission::MemberWrite,
            Permission::MemberRemove,
            Permission::ProviderCredRead,
            Permission::ProviderCredWrite,
            Permission::ProviderCredDelete,
        ] {
            assert!(role_has(Role::Owner, p), "owner should have {:?}", p);
        }
    }
}
