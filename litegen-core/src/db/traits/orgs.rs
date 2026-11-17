use super::*;

/// Who owns an org [`DatabaseStore::create_org_with_owner`] makes: an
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
