mod accounts;
pub(crate) mod listed;
mod lists;
mod stores;
pub(crate) mod rows;
mod postgres;
pub mod sqlite;
pub mod testing;
mod traits;
#[cfg(test)] mod accounts_tests;
#[cfg(test)] mod upgrade_tests;
#[cfg(test)] mod conformance;
#[cfg(test)] mod sqlite_tests;
#[cfg(test)] mod postgres_tests;

pub use listed::Listed;
pub use lists::GenerationText;
pub use traits::OutboxAlert;
pub use postgres::PostgresDatabase;
pub use sqlite::SqliteDatabase;
pub use traits::{AccountChange, FoundKey, PassOver};
pub use traits::{
    key_owner_by_lookups, lease_is_free, lease_record, leases_patch, merge_metadata, DatabaseStore, GenerationWrite, IdempotencyBegin, KeyOwner, LoggedRequest, RequestLogFilter,
    StoredResponse, TenantAuditFilter, Accepted, AuditLogOrg, Disconnected, KeySwitch, NewApiKey, OrgOwner, OwnChange, ResetConfirm, SignIn, SignInWays, IDEMPOTENCY_IN_PROGRESS_STALE, IDEMPOTENCY_TTL,
};
pub use traits::{OutboxAttempt, OutboxDelivery, OutboxOutcome, OutboxRecord, Redelivery, WebhookLogPurged};
pub use traits::{Backlog, JobsUnderWay, PoolUse, RecentOf};
pub use traits::{ExportBatch, ExportFrom, RowAfter};
pub use traits::{FileAccess, FilesDue, TenantFileDeletion, UploadReservation, LET_GO_BY_THE_DISK};
pub use traits::{ApiKeyFilter, GenerationFilter, JobEnd, JobEnded, JobStart, LeasedWork, NameOf, Named, NewJob};
pub use traits::{AccountStore, ApiKeyStore, AuditStore, FileStore, GenerationStore, IdempotencyStore, OrgStore, RequestLogStore, StatsStore, WebhookStore};

/// How long whoever needs the database waits for one of its connections. (sqlx
/// waits as long unless told.)
pub(crate) const WAIT_FOR_A_CONNECTION: std::time::Duration = std::time::Duration::from_secs(30);

pub mod prelude {
    #[cfg(test)]
    pub use super::testing::TestStore;
    pub use super::{AccountStore, ApiKeyStore, AuditStore, FileStore, GenerationStore, IdempotencyStore, OrgStore, RequestLogStore, StatsStore, WebhookStore};
}

/// Whether `e` says that the connection it was asked on is gone: the server ended the session, since it stops or was told
/// to, or the network did.
pub(crate) fn lost_connection(e: &sqlx::Error) -> bool {
    match e {
        sqlx::Error::Io(_) | sqlx::Error::Tls(_) => true,
        sqlx::Error::Database(e) => e.code().is_some_and(|code| code.starts_with("57P")),
        _ => false,
    }
}

/// What the database answers to `asking`, or that it doesn't: as if no connection had come free in time. One that has gone
/// silent (a failover, a firewall that drops a connection without a word) never answers, and the connection looks alive
/// until the operating system gives it up, a quarter of an hour later.
pub(crate) async fn in_time<T, E: From<sqlx::Error>>(asking: impl std::future::Future<Output = Result<T, E>>) -> Result<T, E> {
    tokio::time::timeout(WAIT_FOR_A_CONNECTION, asking).await.unwrap_or_else(|_| Err(sqlx::Error::PoolTimedOut.into()))
}

/// Whether `e` says that nobody can reach the database just now, which passes: it starts again, or another takes its place.
pub(crate) fn is_away(e: &sqlx::Error) -> bool {
    lost_connection(e) || matches!(e, sqlx::Error::PoolTimedOut | sqlx::Error::PoolClosed)
}

/// What stopped the migrations. A database that a newer version has used has some this one doesn't know.
pub(crate) fn not_migrated(e: sqlx::migrate::MigrateError) -> sqlx::Error {
    match e {
        sqlx::migrate::MigrateError::VersionMissing(version) => sqlx::Error::Configuration(
            format!(
                "a newer litegen has used this database: it has migration {version}, which this one doesn't know. Run that version, or restore the backup \
                 taken before the upgrade (docs/upgrading.md)"
            )
            .into(),
        ),
        e => sqlx::Error::Migrate(Box::new(e)),
    }
}

/// The use that is made of `pool`.
pub(crate) fn pool_use<DB: sqlx::Database>(pool: &sqlx::Pool<DB>) -> PoolUse {
    PoolUse { open: pool.size(), idle: pool.num_idle() as u32, most: pool.options().get_max_connections() }
}

/// What the operator says about a Postgres database (`docs/scaling.md`). SQLite asks for nothing.
#[derive(Debug, Clone, Copy)]
pub struct PostgresSettings {
    /// Whether it may hold another application's tables, which litegen's
    /// migrations then change ([`PostgresDatabase::connect`]).
    pub other_tables: bool,
    /// The most connections litegen opens to it at a time.
    pub max_connections: u32,
}

impl PostgresSettings {
    /// A small managed database takes a few dozen connections in all, from
    /// every replica together.
    pub const MAX_CONNECTIONS: u32 = 10;
}

impl Default for PostgresSettings {
    fn default() -> Self {
        Self { other_tables: false, max_connections: Self::MAX_CONNECTIONS }
    }
}

/// Whether that is the URL of a Postgres. Any other is SQLite's.
pub(crate) fn names_postgres(url: &str) -> bool {
    url.starts_with("postgres://") || url.starts_with("postgresql://")
}

/// Connect to the appropriate database backend based on the URL scheme.
///
/// - URLs starting with `postgres://` or `postgresql://` use PostgreSQL, as
///   `postgres` says.
/// - Everything else (including `sqlite://`) uses SQLite.
pub async fn connect(database_url: &str, postgres: PostgresSettings) -> Result<Box<dyn DatabaseStore>, sqlx::Error> {
    if names_postgres(database_url) {
        let db = PostgresDatabase::connect_as(database_url, postgres).await?;
        Ok(Box::new(db))
    } else {
        let db = SqliteDatabase::connect(database_url).await?;
        Ok(Box::new(db))
    }
}
