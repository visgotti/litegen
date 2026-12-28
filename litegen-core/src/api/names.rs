//! Names beside ids. A row says by id whose it is; the name of that key, person, application, organization or end user
//! stands beside the id for a caller who may read it where it comes from: `GET /v1/keys`, an organization's members and
//! applications, its end users. For anybody else it is null, and so it is once there is nothing by that id any more.
//! Every list that has names takes them from here.

use std::collections::{BTreeSet, HashMap};

use super::middleware::{is_platform_admin, KeyContext, Scope};
use crate::auth::permissions::Permission;
use crate::db::{DatabaseStore, NameOf, Named};
use crate::management::types::{EntityLimits, EntityType, SpendGroupBy, SpendLogEntry, SpendReportRow};
use crate::types::RequestLog;

/// Which names of a kind a caller may read.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Which {
    All,
    /// Their own, by this id, and those that are this person's.
    Own(String),
    None,
}

/// The names one caller may read, of one organization.
pub(crate) struct Names<'a> {
    db: &'a dyn DatabaseStore,
    /// The organization whose rows they stand in. None: every organization's.
    org_id: Option<String>,
    /// Whether a name may be another organization's: for whoever runs the gateway, who may read them all.
    anywhere: bool,
    keys: Which,
    people: Which,
    apps: Which,
}

impl<'a> Names<'a> {
    /// Those `ctx` may read beside the rows of `org_id`, whose rows the caller has been let read.
    pub(crate) fn told(db: &'a dyn DatabaseStore, ctx: Option<&KeyContext>, org_id: Option<&str>) -> Self {
        let of = |keys, people, apps| Self { db, org_id: org_id.map(str::to_string), anywhere: false, keys, people, apps };
        let Some(ctx) = ctx else { return of(Which::None, Which::None, Which::None) };
        if is_platform_admin(ctx) {
            return Self { anywhere: true, ..of(Which::All, Which::All, Which::All) };
        }
        let manages = ctx.scopes.contains(&Scope::Admin);
        if let Some(user) = &ctx.user {
            let own = || Which::Own(user.user_id.clone());
            let may = |permission| ctx.permissions.contains(&permission);
            // An app that somebody signed in to lists their keys only with the scope for it, as `GET /v1/keys` has it.
            let keys = match (manages, may(Permission::KeyReadAny), may(Permission::KeyReadOwn)) {
                (true, true, _) => Which::All,
                (true, false, true) => own(),
                _ => Which::None,
            };
            let all_if = |yes, otherwise| if yes { Which::All } else { otherwise };
            return of(keys, all_if(may(Permission::MemberRead), own()), all_if(may(Permission::AppRead), Which::None));
        }
        // A key that manages the organization's keys lists them, and reads in its audit log who did what. Any other knows
        // itself and where it belongs (`GET /v1/auth/key`).
        let its_own = |id: Option<String>| id.map_or(Which::None, Which::Own);
        match manages {
            true => of(Which::All, Which::All, Which::All),
            false => of(its_own(ctx.key_id.map(|id| id.to_string())), Which::None, its_own(ctx.app_id.clone())),
        }
    }

    /// The names of these ids, for those that have one the caller may read.
    pub(crate) async fn of<'i>(&self, what: Named, ids: impl IntoIterator<Item = Option<&'i str>>) -> Result<HashMap<String, String>, sqlx::Error> {
        let which = match what {
            Named::Key => &self.keys,
            Named::Person => &self.people,
            Named::App => &self.apps,
            // Whoever reads an organization's rows may read its name, and the end users they were for.
            Named::Org | Named::EndUser => &Which::All,
        };
        // End users are known by ids of their organization's own, so without one nobody can say whose alias it is.
        let within = self.org_id.as_deref().filter(|_| !self.anywhere || what == Named::EndUser);
        if *which == Which::None || (what == Named::EndUser && within.is_none()) {
            return Ok(HashMap::new());
        }
        let ids: BTreeSet<&str> = ids.into_iter().flatten().collect();
        let ids: Vec<String> = ids.into_iter().map(str::to_string).collect();
        let theirs = |row: &NameOf| match which {
            Which::Own(id) => row.id == *id || row.owner.as_ref() == Some(id),
            _ => true,
        };
        let found = if ids.is_empty() { Vec::new() } else { self.db.names_of(what, &ids, within).await? };
        Ok(found.into_iter().filter(theirs).map(|row| (row.id, row.name)).collect())
    }

    /// Fill in the names of whom requests were made by.
    pub(crate) async fn of_requests<T: Request>(&self, rows: &mut [T]) -> Result<(), sqlx::Error> {
        let keys = self.of(Named::Key, rows.iter().map(|row| row.made_by().0)).await?;
        let people = self.of(Named::Person, rows.iter().map(|row| row.made_by().1)).await?;
        for row in rows {
            let (key, person) = row.made_by();
            let name = |id: Option<&str>, names: &HashMap<String, String>| id.and_then(|id| names.get(id)).cloned();
            let (key, person) = (name(key, &keys), name(person, &people));
            row.name(key, person);
        }
        Ok(())
    }

    /// The same for the spend log, and where each request was made.
    pub(crate) async fn of_spend(&self, rows: &mut [SpendLogEntry]) -> Result<(), sqlx::Error> {
        self.of_requests(rows).await?;
        let orgs = self.of(Named::Org, rows.iter().map(|row| row.org_id.as_deref())).await?;
        let apps = self.of(Named::App, rows.iter().map(|row| row.app_id.as_deref())).await?;
        for row in rows {
            row.org_name = row.org_id.as_ref().and_then(|id| orgs.get(id)).cloned();
            row.app_name = row.app_id.as_ref().and_then(|id| apps.get(id)).cloned();
        }
        Ok(())
    }

    /// Fill in what the groups of a spend report are called.
    pub(crate) async fn of_groups(&self, by: SpendGroupBy, rows: &mut [SpendReportRow]) -> Result<(), sqlx::Error> {
        let what = match by {
            SpendGroupBy::Key => Named::Key,
            SpendGroupBy::User => Named::Person,
            SpendGroupBy::App => Named::App,
            SpendGroupBy::Org => Named::Org,
            SpendGroupBy::EndUser => Named::EndUser,
            _ => return Ok(()),
        };
        let names = self.of(what, rows.iter().map(|row| row.group.as_deref())).await?;
        let orgs = self.of(Named::Org, rows.iter().map(|row| row.org_id.as_deref())).await?;
        for row in rows {
            row.name = row.group.as_ref().and_then(|id| names.get(id)).cloned();
            row.org_name = row.org_id.as_ref().and_then(|id| orgs.get(id)).cloned();
        }
        Ok(())
    }

    /// Fill in whom these rows of an organization's limits hold.
    pub(crate) async fn of_limits(&self, rows: &mut [EntityLimits]) -> Result<(), sqlx::Error> {
        for what in [Named::Key, Named::App, Named::Org, Named::Person, Named::EndUser] {
            let theirs = |row: &EntityLimits| kind(row.entity_type) == what;
            let names = self.of(what, rows.iter().filter(|row| theirs(row)).map(|row| Some(holds(row)))).await?;
            for row in rows.iter_mut().filter(|row| theirs(row)) {
                let id = holds(row);
                row.entity_name = names.get(id).cloned().or_else(|| (what == Named::EndUser).then(|| id.to_string()));
            }
        }
        Ok(())
    }
}

/// What kind of thing the limits of `t` hold.
fn kind(t: EntityType) -> Named {
    match t {
        EntityType::Key => Named::Key,
        EntityType::App => Named::App,
        EntityType::Org | EntityType::OrgCap => Named::Org,
        EntityType::Member => Named::Person,
        EntityType::EndUser => Named::EndUser,
    }
}

/// The id of whom these limits hold: a member's and an end user's stand behind their organization's.
fn holds(limits: &EntityLimits) -> &str {
    let behind = |org: &str| limits.entity_id.strip_prefix(org)?.strip_prefix(':');
    match limits.entity_type {
        EntityType::Member | EntityType::EndUser => limits.org_id.as_deref().and_then(behind).unwrap_or(&limits.entity_id),
        _ => &limits.entity_id,
    }
}

/// A row about a request, which says by id who made it.
pub(crate) trait Request {
    /// The key it was made with, and the person it is counted as.
    fn made_by(&self) -> (Option<&str>, Option<&str>);
    fn name(&mut self, key: Option<String>, person: Option<String>);
}

macro_rules! names_a_maker {
    ($($row:ty),+) => {$(
        impl Request for $row {
            fn made_by(&self) -> (Option<&str>, Option<&str>) {
                (self.key_id.as_deref(), self.user_id.as_deref())
            }

            fn name(&mut self, key: Option<String>, person: Option<String>) {
                (self.key_name, self.user_email) = (key, person);
            }
        }
    )+};
}
names_a_maker!(RequestLog, SpendLogEntry);
