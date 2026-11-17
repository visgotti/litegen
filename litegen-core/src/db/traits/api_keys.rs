use super::*;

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

/// [`DatabaseStore::lookup_api_key_with_owner`] by its three lookups: the
/// key, its maker, and the maker's membership. The trait's default, and what
/// the one-statement overrides must answer alike.
pub async fn key_owner_by_lookups<D: DatabaseStore + ?Sized>(db: &D, key_hash: &str, null_org: Option<&str>) -> Result<Option<(ApiKey, KeyOwner)>, sqlx::Error> {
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
    Ok(Some((key, owner)))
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
