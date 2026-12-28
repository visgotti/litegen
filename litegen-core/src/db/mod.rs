mod accounts;
#[cfg(test)]
mod accounts_tests;
#[cfg(test)]
mod conformance;
#[cfg(test)]
mod defaults_tests;
#[cfg(test)]
pub(crate) mod door;
pub(crate) mod listed;
mod lists;
mod postgres;
#[cfg(test)]
mod postgres_tests;
pub(crate) mod rows;
pub mod sqlite;
#[cfg(test)]
mod sqlite_tests;
mod stores;
pub(crate) mod sums;
pub mod testing;
mod traits;
#[cfg(test)]
pub(crate) mod upgrade_tests;
mod written;

pub use listed::Listed;
pub use lists::GenerationText;
pub use postgres::PostgresDatabase;
#[cfg(test)]
pub(crate) use postgres::StatementLimits;
pub(crate) use rows::more_artifacts;
pub use sqlite::SqliteDatabase;
pub use traits::OutboxAlert;
pub use traits::{
    key_owner_by_lookups, lease_is_free, lease_record, leases_patch, merge_metadata, Accepted, AuditLogOrg, DatabaseStore, Disconnected, GenerationWrite,
    IdempotencyBegin, KeyOwner, KeyRefusal, KeySwitch, KeyWriter, LoggedRequest, NewApiKey, OrgOwner, OwnChange, RequestLogFilter, ResetConfirm, SignIn,
    SignInWays, StoredResponse, TenantAuditFilter, IDEMPOTENCY_IN_PROGRESS_STALE, IDEMPOTENCY_TTL,
};
pub use traits::{AccountChange, FoundKey, KeptCredential, PassOver};
pub use traits::{AccountStore, ApiKeyStore, AuditStore, FileStore, GenerationStore, IdempotencyStore, OrgStore, RequestLogStore, StatsStore, WebhookStore};
pub use traits::{ApiKeyFilter, GenerationFilter, JobEnd, JobEnded, JobStart, LeasedWork, NameOf, Named, NewJob};
pub use traits::{Backlog, JobsUnderWay, PoolUse, RecentOf};
pub use traits::{ExportBatch, ExportFrom, RowAfter};
pub use traits::{FileAccess, FilesDue, TenantFileDeletion, UploadReservation, LET_GO_BY_THE_DISK};
pub use traits::{OutboxAttempt, OutboxDelivery, OutboxOutcome, OutboxRecord, Redelivery, WebhookLogPurged};
pub(crate) use written::{until_it_stands, SoFar};

/// Each database's transactions, and the connection that one runs on. SQLite's
/// are sqlx's own. Postgres is behind a network, where a connection can fall
/// silent, so whatever is asked there passes one of ours.
pub(crate) trait Transacts: sqlx::Database {
    type Transaction;
    type Held;
}

impl Transacts for sqlx::Sqlite {
    type Transaction = sqlx::Transaction<'static, sqlx::Sqlite>;
    type Held = sqlx::SqliteConnection;
}

impl Transacts for sqlx::Postgres {
    type Transaction = postgres::Transaction;
    type Held = postgres::Connection;
}

pub(crate) type Transaction<DB> = <DB as Transacts>::Transaction;
pub(crate) type Held<DB> = <DB as Transacts>::Held;

/// How long whoever needs the database waits for one of its connections. (sqlx
/// waits as long unless told.)
pub(crate) const WAIT_FOR_A_CONNECTION: std::time::Duration = std::time::Duration::from_secs(30);

pub mod prelude {
    #[cfg(test)]
    pub use super::testing::TestStore;
    pub use super::{AccountStore, ApiKeyStore, AuditStore, FileStore, GenerationStore, IdempotencyStore, OrgStore, RequestLogStore, StatsStore, WebhookStore};
}

/// What an error of the database is about. This is the one place that says it, for all who have to know: whoever asked is told to
/// come again, or that it is a fault; what has to be there is tried again; and a connection that is of no more use is closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum About {
    /// What was asked: asked again, it comes to the same.
    Statement,
    /// The moment, which passes: the database starts again, or another takes its place; it has room again, or takes writes; or
    /// somebody lets go of what they hold.
    Moment,
    /// The moment, and the connection: the server or the network has ended it. Or its server takes no writes. After a failover the
    /// old one may go on answering so, and only a new connection leads to the one that has taken its place.
    Connection,
}

fn about(e: &sqlx::Error) -> About {
    use sqlx::Error;
    let code = match e {
        Error::PoolTimedOut | Error::PoolClosed => return About::Moment,
        Error::Io(_) if nobody_heard(e) => return About::Moment,
        Error::Io(_) | Error::Tls(_) | Error::WorkerCrashed => return About::Connection,
        Error::Database(e) => e.code().unwrap_or_default(),
        _ => return About::Statement,
    };
    // A number of up to four digits is SQLite's, its last byte the kind: whoever else has the file holds it (`BUSY`, `PROTOCOL`), or
    // the memory, the file or its disk fails it just now (`NOMEM`, `READONLY`, `IOERR`, `FULL`, `CANTOPEN`).
    if code.len() < 5 {
        let passes = code.parse::<i32>().is_ok_and(|code| matches!(code & 0xff, 5 | 7 | 8 | 10 | 13 | 14 | 15));
        return if passes { About::Moment } else { About::Statement };
    }
    // Postgres', by their classes (https://www.postgresql.org/docs/current/errcodes-appendix.html).
    match &*code {
        // The server ended a transaction that lay open for too long, and the connection with it.
        "25006" | "25P03" | "25P04" => About::Connection,
        // A limit that the operator has set for a statement (`temp_file_limit`), and a constraint.
        "53400" | "40002" => About::Statement,
        // A lock wasn't to be had in time, or the statement was cancelled, by its time limit or by somebody. A disk failed.
        "55006" | "55P03" | "57000" | "57014" | "58000" | "58030" => About::Moment,
        _ if ["08", "57P"].iter().any(|class| code.starts_with(class)) => About::Connection,
        // Another transaction was in the way. There is no more room, on the disk, in the memory or for a connection.
        _ if ["40", "53"].iter().any(|class| code.starts_with(class)) => About::Moment,
        _ => About::Statement,
    }
}

/// Whether `e` says that the connection it was asked on is of no more use.
pub(crate) fn lost_connection(e: &sqlx::Error) -> bool {
    about(e) == About::Connection
}

/// Whether `e` says nothing against what was asked: the database can't be used for it just now, and later it can.
pub(crate) fn is_away(e: &sqlx::Error) -> bool {
    about(e) != About::Statement
}

/// Whether what was asked may have been done, though `e` came of it: its answer was lost. Where the database says no, or nobody could
/// be asked, it was not.
pub(crate) fn may_have_landed(e: &sqlx::Error) -> bool {
    match e {
        sqlx::Error::Io(_) => !nobody_heard(e),
        sqlx::Error::Tls(_) | sqlx::Error::WorkerCrashed => true,
        // Whoever ends a connection may do so after the last commit on it.
        sqlx::Error::Database(e) => e.code().is_some_and(|code| code.starts_with("08") || code.starts_with("57P")),
        _ => false,
    }
}

/// Why there was no connection to ask anything on.
#[derive(Debug)]
struct NobodyHeard(String);

impl std::fmt::Display for NobodyHeard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "no connection could be made: {}", self.0)
    }
}

impl std::error::Error for NobodyHeard {}

/// The error of whoever wanted to ask something and got no connection, for `why`. Whatever that says, it is not about what they
/// would have asked.
pub(crate) fn no_connection(why: &sqlx::Error) -> sqlx::Error {
    std::io::Error::new(std::io::ErrorKind::NotConnected, NobodyHeard(why.to_string())).into()
}

fn nobody_heard(e: &sqlx::Error) -> bool {
    matches!(e, sqlx::Error::Io(e) if e.get_ref().is_some_and(|why| why.is::<NobodyHeard>()))
}

/// What the database answers to `asking`, or that it doesn't: as if no connection had come free in time. Whoever waits for a
/// connection, and then for one that has gone silent (a failover, a firewall that drops it without a word), would wait longer.
pub(crate) async fn in_time<T, E: From<sqlx::Error>>(asking: impl std::future::Future<Output = Result<T, E>>) -> Result<T, E> {
    tokio::time::timeout(WAIT_FOR_A_CONNECTION, asking).await.unwrap_or_else(|_| Err(sqlx::Error::PoolTimedOut.into()))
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
