use super::*;

/// Who owns an org [`OrgStore::create_org_with_owner`] makes: an
/// account that exists (`POST /v1/orgs`), or one made with it (a hosted
/// signup, by password or OAuth).
#[derive(Clone, Copy, Debug)]
pub enum OrgOwner<'a> {
    Existing(&'a str),
    New(&'a User),
}

impl OrgOwner<'_> {
    /// The owner's account id.
    pub fn user_id(&self) -> &str {
        match self {
            OrgOwner::Existing(id) => id,
            OrgOwner::New(user) => &user.id,
        }
    }
}

/// What an id in a list stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Named {
    Key,
    Person,
    App,
    Org,
    /// By its id in the one organization that is asked about.
    EndUser,
}

/// What one of them is called: a key, an app and an org by its name, a person
/// by their e-mail address, an end user by its alias.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct NameOf {
    pub id: String,
    pub name: String,
    /// Whose key it is, if it is anybody's.
    pub owner: Option<String>,
}

/// A vendor credential of an org's own, as it is kept: under the name of its provider, sealed with the secrets key.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct KeptCredential {
    pub org_id: String,
    pub provider: String,
    pub ciphertext: String,
    pub nonce: String,
}

/// Where a person stands in an organization, for a request that acts there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Standing {
    pub org_id: String,
    pub role: Role,
    /// The organization's, while its operator has it suspended.
    pub suspended: Option<Suspension>,
}
