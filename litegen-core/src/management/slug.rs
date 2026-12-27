//! New organizations and applications, each under a slug of its own.
//!
//! A slug is looked for and then written, and somebody else can write it in between. The database's UNIQUE lets one of
//! them have it, and the other looks again.

use uuid::Uuid;

use crate::db::{DatabaseStore, OrgOwner};
use crate::types::{Application, Organization};

/// How often to look for a free slug before taking one that nobody else can want.
const LOOKS: usize = 5;

/// Make an organization named `name` for `owner`, with its first application, all together or not at all: with `cap_usd`, what
/// the gateway's operator lets it use too, in place of the gateway's default.
pub async fn new_org(db: &dyn DatabaseStore, name: &str, owner: OrgOwner<'_>, cap_usd: Option<f64>) -> Result<Organization, sqlx::Error> {
    let base = slugify(name);
    for _ in 0..LOOKS {
        let org = organization(name, free_org_slug(db, &base).await?);
        match db.create_org_with_owner(&org, &application(&org.id, "Default", "default".into()), owner, cap_usd).await {
            Err(e) if slug_was_taken(&e) => {}
            made => return made.map(|()| org),
        }
    }
    let org = organization(name, format!("{base}-{}", Uuid::new_v4()));
    db.create_org_with_owner(&org, &application(&org.id, "Default", "default".into()), owner, cap_usd).await?;
    Ok(org)
}

/// Make an application named `name` in `org_id`.
pub async fn new_app(db: &dyn DatabaseStore, org_id: &str, name: &str) -> Result<Application, sqlx::Error> {
    let base = slugify(name);
    for _ in 0..LOOKS {
        let app = application(org_id, name, free_app_slug(db, org_id, &base).await?);
        match db.create_application(&app).await {
            Err(e) if slug_was_taken(&e) => {}
            made => return made.map(|()| app),
        }
    }
    let app = application(org_id, name, format!("{base}-{}", Uuid::new_v4()));
    db.create_application(&app).await?;
    Ok(app)
}

fn organization(name: &str, slug: String) -> Organization {
    let now = chrono::Utc::now();
    Organization { id: Uuid::new_v4().to_string(), name: name.into(), slug, plan: "free".into(), status: "active".into(), created_at: now, updated_at: now }
}

fn application(org_id: &str, name: &str, slug: String) -> Application {
    let now = chrono::Utc::now();
    Application { id: Uuid::new_v4().to_string(), org_id: org_id.into(), name: name.into(), slug, status: "active".into(), created_at: now, updated_at: now }
}

/// Whether a write failed because its slug had been taken: SQLite names the column, Postgres the constraint after it. (The
/// owner's account goes in with an organization, and its email may be the one that is taken.)
fn slug_was_taken(e: &sqlx::Error) -> bool {
    e.as_database_error().is_some_and(|e| e.is_unique_violation() && e.message().contains("slug"))
}

/// Lowercase, replace non-alphanumeric runs with '-', trim leading/trailing '-'.
pub fn slugify(s: &str) -> String {
    let slug: String = s
        .trim()
        .to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '-' })
        .collect();
    let slug = slug.trim_matches('-').to_string();
    if slug.is_empty() {
        "org".to_string()
    } else {
        slug
    }
}

/// `base`, or the first of `base-2`, `base-3`, … that no organization has.
async fn free_org_slug(db: &dyn DatabaseStore, base: &str) -> Result<String, sqlx::Error> {
    for slug in numbered(base) {
        if db.get_org_by_slug(&slug).await?.is_none() {
            return Ok(slug);
        }
    }
    Ok(format!("{base}-{}", Uuid::new_v4()))
}

/// `base`, or the first of `base-2`, `base-3`, … that no application of `org_id` has.
async fn free_app_slug(db: &dyn DatabaseStore, org_id: &str, base: &str) -> Result<String, sqlx::Error> {
    let taken: std::collections::HashSet<String> = db.app_slugs(org_id, base).await?.into_iter().collect();
    Ok(numbered(base).find(|slug| !taken.contains(slug)).unwrap_or_else(|| format!("{base}-{}", Uuid::new_v4())))
}

fn numbered(base: &str) -> impl Iterator<Item = String> + '_ {
    std::iter::once(base.to_string()).chain((2..10_000).map(move |n| format!("{base}-{n}")))
}

/// Derive a default org name from the local-part of an email address.
pub fn default_org_name_from_email(email: &str) -> String {
    email.split('@').next().unwrap_or("My Org").to_string()
}
