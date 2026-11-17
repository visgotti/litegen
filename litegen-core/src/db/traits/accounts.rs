use super::*;

/// What [`DatabaseStore::change_own_password`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PasswordChange {
    /// Written, and the other sign-ins ended.
    Done,
    /// Nothing written: since the current password was checked, the account's
    /// sign-in ended (a reset, a deactivation or another password change
    /// committed, or the sending session is gone), or its password moved.
    SignInEnded,
}

/// The sign-in a person's request acts under, for a write that must land
/// only while it is live (review round 6, finding 2): a reset, a
/// deactivation or a password change that commits while the request runs
/// ends it, and the write then stores nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignIn<'a> {
    /// No sign-in that any of those ends: the master key (and dev mode,
    /// which acts as it). The write is unconditional.
    MasterKey,
    /// A dashboard session, by its stored id (`sessions.id`, the hash of its
    /// cookie): live while it is at its account's sign-in epoch and the
    /// account is active.
    Session(&'a str),
    /// An app's OAuth grant (`mcp_oauth_grants.id`): live while it is not
    /// revoked, is at its person's sign-in epoch, and the person is active.
    Grant(&'a str),
}

/// What [`DatabaseStore::confirm_password_reset`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResetConfirm {
    /// The token was consumed and `user_id`'s password set; `reactivated`
    /// when the account was deactivated and is active again;
    /// `revoked_invitations`, the pending invitations it had sent (review
    /// round 5, finding 3), for the audit log.
    Done { user_id: String, reactivated: bool, revoked_invitations: Vec<Invitation> },
    /// No unused token by that hash: unknown, already used, or used meanwhile.
    Unusable,
    /// The link's issuer may no longer issue it (inactive, or no longer
    /// outranking the account everywhere, or no longer allowed to reactivate
    /// it): nothing changed (review round 4, findings 4 and 5).
    IssuerRevoked,
}
