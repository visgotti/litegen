use super::*;
use crate::management::set_by_others::{Loosens, Setter};
use crate::management::types::LimitsInput;

/// An API key to make, with all that is set of it from the start.
#[derive(Clone, Copy)]
pub struct NewApiKey<'a> {
    pub org_id: &'a str,
    pub app_id: &'a str,
    pub public_id: &'a str,
    pub name: &'a str,
    pub key_hash: &'a str,
    pub key_prefix: &'a str,
    pub token_quota: Option<f64>,
    pub rpm_limit: Option<u32>,
    pub scopes: &'a str,
    /// `""` is none.
    pub webhook_url: Option<&'a str>,
    pub expires_at: Option<chrono::DateTime<chrono::Utc>>,
    /// The person it belongs to, with whom it ends. Without one it is its org's.
    pub owner_user_id: Option<&'a str>,
    /// Its limits, and when the window of their budget first ends.
    pub limits: Option<(&'a LimitsInput, Option<chrono::DateTime<chrono::Utc>>)>,
}

/// Where the person who made an API key stands in the key's org.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyOwner {
    /// Nobody made it: a key made with the master key belongs to its org.
    None,
    /// Its maker is an active member of the key's org, with this role.
    Member(Role),
    /// Its maker is deactivated, gone, or no longer a member of the key's
    /// org (or holds a role litegen can't read): the key no longer works.
    Gone,
}

/// A key that is switched on, and what else is known of whoever sends it.
#[derive(Debug, Clone)]
pub struct FoundKey {
    pub key: ApiKey,
    pub owner: KeyOwner,
    /// Its organization's, while the gateway's operator has it suspended.
    pub suspended: Option<Suspension>,
}

/// What narrows a list of keys. A `None` narrows nothing.
#[derive(Debug, Clone, Copy, Default)]
pub struct ApiKeyFilter<'a> {
    /// Only this person's.
    pub owner: Option<&'a str>,
    /// Only those that have this in their name, in their public id or in what is
    /// shown of their secret, in any case.
    pub q: Option<&'a str>,
    pub status: Option<KeyStatus>,
}

/// Who writes a key.
#[derive(Debug, Clone, Copy)]
pub struct KeyWriter<'a> {
    /// The id of the account, or of the key that belongs to its org, or
    /// `master-key`: whose a block of it is, say.
    pub by: &'a str,
    /// Whether they may write any key of its org, and not their own alone.
    pub any: bool,
}

impl KeyWriter<'static> {
    pub const MASTER: Self = Self { by: "master-key", any: true };
}

impl KeyWriter<'_> {
    /// How they stand to a key of `owner`'s.
    pub(crate) fn stands_to(self, owner: Option<&str>) -> Setter {
        match (owner == Some(self.by), self.any) {
            (false, _) => Setter::Another,
            (true, true) => Setter::Freely,
            (true, false) => Setter::Held,
        }
    }
}

/// Why a key, or its limits, stayed as they were.
#[derive(Debug, thiserror::Error)]
pub enum KeyRefusal {
    /// It is the writer's own, and they would have loosened what somebody else set.
    #[error(transparent)]
    Loosens(#[from] Loosens),
    /// It can't be switched on: it was revoked, or somebody else blocked it.
    #[error("the key stays off: {0:?}")]
    StaysOff(KeySwitch),
    #[error(transparent)]
    Db(#[from] sqlx::Error),
}

/// What switching a key on or off did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeySwitch {
    /// It is on, or off, as asked.
    Done,
    /// It was revoked, which nothing undoes.
    Revoked,
    /// Somebody else blocked it, so the person it belongs to can't switch it
    /// on, unless they are its org's Owner.
    BlockedByAnother,
}

/// [`ApiKeyStore::lookup_api_key_with_owner`] by its lookups: the key, its
/// maker, the maker's membership, and whether its organization is suspended.
/// The trait's default, and what the one-statement overrides must answer alike.
pub async fn key_owner_by_lookups<D: DatabaseStore + ?Sized>(db: &D, key_hash: &str, null_org: Option<&str>) -> Result<Option<FoundKey>, sqlx::Error> {
    let Some(key) = db.lookup_api_key_by_hash(key_hash).await? else { return Ok(None) };
    let owner = match key.owner_user_id.as_deref() {
        None => KeyOwner::None,
        Some(user_id) => match key.org_id.as_deref().or(null_org) {
            None => KeyOwner::Gone,
            Some(org_id) => match db.get_user_by_id(user_id).await? {
                Some(user) if user.is_active => db.get_membership(org_id, user_id).await?.map_or(KeyOwner::Gone, KeyOwner::Member),
                _ => KeyOwner::Gone,
            },
        },
    };
    let org: Vec<String> = key.org_id.iter().cloned().collect();
    let suspended = db.suspensions_of(&org).await?.into_values().next();
    Ok(Some(FoundKey { key, owner, suspended }))
}

/// What a joined lookup read about a key's maker (`users.is_active` and
/// `organization_members.role`, both NULL when nothing matched), as
/// [`key_owner_by_lookups`] judges it.
pub(crate) fn key_owner_of(owner_user_id: Option<&str>, owner_active: Option<bool>, owner_role: Option<&str>) -> KeyOwner {
    match owner_user_id {
        None => KeyOwner::None,
        Some(_) => match (owner_active, owner_role.and_then(Role::parse)) {
            (Some(true), Some(role)) => KeyOwner::Member(role),
            _ => KeyOwner::Gone,
        },
    }
}

#[cfg(test)]
mod key_owner_tests {
    use super::*;

    /// Payloads review #7 (the parity test's unparseable role): the joined
    /// statement hands back the member's role as stored text, and a text that
    /// names no role grants none: the key's owner counts as gone, as
    /// `get_membership` (which parses the same text with `Role::parse`) makes
    /// the three lookups judge it. Both schemas `CHECK` the column against
    /// the four roles, so no database row can carry such a text and the
    /// parity test, which goes through the database, can't hold this case.
    #[test]
    fn a_role_text_that_names_no_role_grants_none() {
        for text in ["superuser", "Admin", " admin", ""] {
            assert_eq!(key_owner_of(Some("u"), Some(true), Some(text)), KeyOwner::Gone, "{text:?}");
        }
        assert_eq!(key_owner_of(Some("u"), Some(true), Some("admin")), KeyOwner::Member(Role::Admin));
        assert_eq!(key_owner_of(Some("u"), Some(false), Some("admin")), KeyOwner::Gone, "an inactive maker");
        assert_eq!(key_owner_of(Some("u"), None, None), KeyOwner::Gone, "a maker with no row");
        assert_eq!(key_owner_of(None, None, None), KeyOwner::None);
    }
}
