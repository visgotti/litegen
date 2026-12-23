mod rows;
mod postgres;
pub mod sqlite;
mod traits;
#[cfg(test)] mod conformance;
#[cfg(test)] mod sqlite_tests;
#[cfg(test)] mod postgres_tests;

pub use postgres::PostgresDatabase;
pub use sqlite::SqliteDatabase;
pub use traits::{
    key_owner_by_lookups, lease_is_free, leases_patch, merge_metadata, stage_claim_record, DatabaseStore, GenerationWrite, IdempotencyBegin, KeyOwner, RequestLogFilter,
    StoredResponse, TenantAuditFilter, AuditLogOrg, OrgOwner, PasswordChange, ResetConfirm, SignIn, IDEMPOTENCY_IN_PROGRESS_STALE, IDEMPOTENCY_TTL,
};
pub use traits::{OutboxAttempt, OutboxDelivery, OutboxOutcome, OutboxRecord, Redelivery, WebhookLogPurged};
pub use traits::{TenantFileDeletion, UploadReservation};
pub use traits::{AccountStore, ApiKeyStore, AuditStore, FileStore, GenerationStore, IdempotencyStore, OrgStore, RequestLogStore, StatsStore, WebhookStore};
pub(crate) use traits::kept_file_urls;

pub mod prelude {
    pub use super::{AccountStore, ApiKeyStore, AuditStore, FileStore, GenerationStore, IdempotencyStore, OrgStore, RequestLogStore, StatsStore, WebhookStore};
}

/// Connect to the appropriate database backend based on the URL scheme.
///
/// - URLs starting with `postgres://` or `postgresql://` use PostgreSQL.
/// - Everything else (including `sqlite://`) uses SQLite.
pub async fn connect(database_url: &str) -> Result<Box<dyn DatabaseStore>, sqlx::Error> {
    if database_url.starts_with("postgres://") || database_url.starts_with("postgresql://") {
        let db = PostgresDatabase::connect(database_url).await?;
        Ok(Box::new(db))
    } else {
        let db = SqliteDatabase::connect(database_url).await?;
        Ok(Box::new(db))
    }
}
