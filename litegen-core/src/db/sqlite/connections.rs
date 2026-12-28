//! The connections to a SQLite database: one for everything that writes, and some that read beside it.
//!
//! SQLite takes one writer at a time and has no queue for the others: each asks again and again whether it may, and gives up
//! after five seconds (`database is locked`), whatever it had to write. So whoever writes waits here, for the one connection
//! that does, in the order they came. Which connection a statement takes is read off the statement: nobody has to know.
//!
//! The database keeps a write-ahead log, with which nobody who reads holds up the one who writes, nor the other way round.

use futures::future::BoxFuture;
use futures::stream::BoxStream;
use futures::TryStreamExt;
use sqlx::sqlite::{Sqlite, SqliteConnectOptions, SqlitePool, SqlitePoolOptions, SqliteQueryResult, SqliteRow, SqliteStatement, SqliteTypeInfo};
use sqlx::{Connection, Describe, Either, Execute, Executor, SqliteConnection, Transaction};

use crate::util::machine::{memory, Memory};

/// So many read at a time.
const READERS: u32 = 10;

/// The most bytes that a connection keeps of the pages it has read: a report over a large log goes back to the same ones again
/// and again. With the 2 MB that SQLite takes by itself eight reports at once took three times as long, and with more than this
/// hardly less.
const MOST_OF_A_CACHE: u64 = 16 << 20;
const LEAST_OF_A_CACHE: u64 = 2 << 20;

/// How many bytes each connection keeps where litegen may use so much memory: a sixteenth of it for all of them together. A
/// query that sorts takes as much again while it does.
fn cache_of_each(memory: Option<Memory>) -> u64 {
    let share = |memory: Memory| memory.bytes / 16 / u64::from(READERS + 1);
    memory.map_or(MOST_OF_A_CACHE, share).clamp(LEAST_OF_A_CACHE, MOST_OF_A_CACHE)
}

/// The most bytes that the log keeps on the disk once it has gone into the database. One long delete or upgrade may
/// have made gigabytes of it, which would stay.
const LOG_STAYS: &str = "67108864";

#[derive(Debug, Clone)]
pub(crate) struct Connections {
    readers: SqlitePool,
    writer: SqlitePool,
}

impl Connections {
    pub(super) async fn open(options: SqliteConnectOptions) -> Result<Self, sqlx::Error> {
        // Another program may write as well: an operator's, tidying up.
        let options = options.busy_timeout(crate::db::WAIT_FOR_A_CONNECTION).pragma("journal_size_limit", LOG_STAYS);
        // In KiB, which SQLite tells from a number of pages by the sign.
        let options = options.pragma("cache_size", format!("-{}", cache_of_each(memory()) >> 10));
        let pool = |most| {
            SqlitePoolOptions::new()
                .max_connections(most)
                .acquire_timeout(crate::db::WAIT_FOR_A_CONNECTION)
                .after_release(|connection, _| Box::pin(has_nothing_open(connection)))
        };
        let writer = pool(1).connect_with(options.clone()).await?;
        Ok(Self { readers: pool(READERS).connect_lazy_with(options), writer })
    }

    /// Have the database keep a write-ahead log, which it then does for good, or say why it can't: on a network share, say,
    /// where the connections can't share the memory it takes, or while another program is using the database. Without one
    /// it works as well, but whoever writes waits for whoever reads.
    pub(super) async fn log_ahead(&self) -> Result<(), String> {
        match sqlx::query_scalar::<_, String>("PRAGMA journal_mode = WAL").fetch_one(&self.writer).await {
            // One in memory has no files, and needs no log.
            Ok(mode) if mode == "wal" || mode == "memory" => Ok(()),
            Ok(mode) => Err(format!("SQLite stays with its journal mode `{mode}`")),
            Err(e) => Err(super::cause(&e)),
        }
    }

    /// The connection that writes.
    pub(super) fn writer(&self) -> &SqlitePool {
        &self.writer
    }

    /// Tests only: those that read.
    #[cfg(test)]
    pub(crate) fn readers(&self) -> &SqlitePool {
        &self.readers
    }

    /// A transaction, on the connection that writes. What is asked in it goes to it, never to `self`: whoever holds that
    /// connection and waits for it waits for ever.
    pub(crate) async fn begin(&self) -> Result<Transaction<'static, Sqlite>, sqlx::Error> {
        self.writer.begin().await
    }

    /// The same, begun with `statement`.
    pub(crate) async fn begin_with(&self, statement: &'static str) -> Result<Transaction<'static, Sqlite>, sqlx::Error> {
        self.writer.begin_with(statement).await
    }

    /// The use that is made of them, all together.
    pub(crate) fn in_use(&self) -> crate::db::PoolUse {
        let (reading, writing) = (crate::db::pool_use(&self.readers), crate::db::pool_use(&self.writer));
        crate::db::PoolUse { open: reading.open + writing.open, idle: reading.idle + writing.idle, most: reading.most + writing.most }
    }

    /// Let go of the database. With the last connection the log goes into it, so its one file is all of it again.
    pub(crate) async fn close(&self) {
        self.readers.close().await;
        self.writer.close().await;
    }

    /// The connections that `sql` takes one of.
    fn of(&self, sql: &str) -> &SqlitePool {
        if only_reads(sql) {
            &self.readers
        } else {
            &self.writer
        }
    }
}

/// Whether `connection` can go back to the others, with no transaction left open on it. One that can't is closed, and another
/// takes its place at once.
///
/// SQLite ends a transaction by itself when its disk is full or fails it. sqlx, which counts them, then has nothing to roll
/// back, and counts one for good: whatever is written next is a part of it, answered as done, seen by nobody else, and gone with
/// the connection. The same is left behind by whoever leaves just as their transaction has begun.
async fn has_nothing_open(connection: &mut SqliteConnection) -> Result<bool, sqlx::Error> {
    if connection.is_in_transaction() {
        // It may be about to roll one back: this waits its turn behind that.
        connection.ping().await?;
    }
    let open = connection.is_in_transaction();
    // On a full disk every change ends so.
    static SAID: crate::shared::Throttle = crate::shared::Throttle::new();
    if open && SAID.due(std::time::Instant::now()) {
        tracing::warn!(
            "a connection to the SQLite database was left within a transaction, as a full disk leaves it: it is closed, and another takes its place"
        );
    }
    Ok(!open)
}

/// Whether `sql` is plainly a `SELECT`. Anything else goes to the connection that writes, which can read as well.
fn only_reads(sql: &str) -> bool {
    sql.trim_start().get(..6).is_some_and(|word| word.eq_ignore_ascii_case("select"))
}

impl<'p> Executor<'p> for &'_ Connections {
    type Database = Sqlite;

    fn fetch_many<'e, 'q: 'e, E>(self, query: E) -> BoxStream<'e, Result<Either<SqliteQueryResult, SqliteRow>, sqlx::Error>>
    where
        'p: 'e,
        E: 'q + Execute<'q, Sqlite>,
    {
        self.of(query.sql()).fetch_many(query)
    }

    fn fetch_optional<'e, 'q: 'e, E>(self, query: E) -> BoxFuture<'e, Result<Option<SqliteRow>, sqlx::Error>>
    where
        'p: 'e,
        E: 'q + Execute<'q, Sqlite>,
    {
        if only_reads(query.sql()) {
            return self.readers.fetch_optional(query);
        }
        // To its end: what it wrote is kept only there, and a disk that is full says so only there. sqlx leaves a statement at
        // its first row, and passes over what the end says.
        let mut answers = self.writer.fetch_many(query);
        Box::pin(async move {
            let mut first = None;
            while let Some(answer) = answers.try_next().await? {
                if let Either::Right(row) = answer {
                    first.get_or_insert(row);
                }
            }
            Ok(first)
        })
    }

    fn prepare_with<'e, 'q: 'e>(self, sql: &'q str, parameters: &'e [SqliteTypeInfo]) -> BoxFuture<'e, Result<SqliteStatement<'q>, sqlx::Error>>
    where
        'p: 'e,
    {
        self.of(sql).prepare_with(sql, parameters)
    }

    fn describe<'e, 'q: 'e>(self, sql: &'q str) -> BoxFuture<'e, Result<Describe<Sqlite>, sqlx::Error>>
    where
        'p: 'e,
    {
        self.of(sql).describe(sql)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::prelude::*;
    use crate::db::{DatabaseStore, SqliteDatabase};

    fn url_in(dir: &tempfile::TempDir) -> String {
        format!("sqlite:{}?mode=rwc", dir.path().join("litegen.db").display())
    }

    #[test]
    fn only_a_select_is_read_beside_the_writer() {
        for sql in ["SELECT 1", "\n            select id FROM users", "SELECT EXISTS (SELECT 1 FROM webhook_outbox)"] {
            assert!(only_reads(sql), "{sql}");
        }
        for sql in ["UPDATE users SET id = id RETURNING id", "WITH n AS (SELECT 1) DELETE FROM users", "PRAGMA user_version", "SELEC", "", "é"] {
            assert!(!only_reads(sql), "{sql}");
        }
    }

    /// As its crate builds SQLite, every connection of the process reads through one cache, behind one lock that is taken for
    /// each page: eight reports at once took twenty times as long as one, and held up every picture. What takes that out of it
    /// is in `.cargo/config.toml`, which a build made elsewhere doesn't read.
    #[tokio::test]
    async fn sqlite_is_built_with_a_cache_for_each_connection() {
        let db = SqliteDatabase::connect("sqlite::memory:").await.unwrap();
        let built: Vec<String> = sqlx::query_scalar("PRAGMA compile_options").fetch_all(db.pool().writer()).await.unwrap();
        assert!(built.iter().any(|option| option.starts_with("THREADSAFE")), "it says how it is built: {built:?}");
        assert!(!built.iter().any(|option| option == "ENABLE_MEMORY_MANAGEMENT"), "built without LIBSQLITE3_FLAGS of .cargo/config.toml: {built:?}");
    }

    /// What all of them keep together stays a small part of the memory there is, and is worth having on a small machine too.
    #[tokio::test]
    async fn the_caches_of_all_connections_fit_the_machine() {
        let of = |mib: u64| cache_of_each(Some(Memory { bytes: mib << 20, held_by: crate::util::machine::HeldBy::Machine }));
        assert_eq!([64 << 10, 4096, 2816].map(of), [16 << 20; 3]);
        assert_eq!(cache_of_each(None), 16 << 20, "where nobody knows, as on a large machine");
        for mib in [2048, 1024, 512] {
            let each = of(mib);
            assert!(each > LEAST_OF_A_CACHE && each * u64::from(READERS + 1) <= (mib << 20) / 16, "{each} bytes each at {mib} MiB");
        }
        assert_eq!(of(128), 2 << 20, "never less than SQLite takes by itself");
        let db = SqliteDatabase::connect("sqlite::memory:").await.unwrap();
        for pool in [db.pool().writer(), db.pool().readers()] {
            let kib: i64 = sqlx::query_scalar("PRAGMA cache_size").fetch_one(pool).await.unwrap();
            assert_eq!(kib, -(cache_of_each(memory()) as i64 >> 10), "in KiB");
        }
    }

    /// Whoever copies the one file of a stopped litegen has the whole database.
    #[tokio::test]
    async fn a_database_let_go_of_is_one_file_again() {
        let dir = tempfile::tempdir().unwrap();
        let files = || {
            let mut names: Vec<String> = std::fs::read_dir(dir.path()).unwrap().map(|f| f.unwrap().file_name().into_string().unwrap()).collect();
            names.sort();
            names
        };
        let db = SqliteDatabase::connect(&url_in(&dir)).await.unwrap();
        db.create_api_key("kept", "hash", "lg-kept", None, None, "read", None).await.unwrap();
        assert_eq!(db.list_api_keys().await.unwrap().len(), 1);
        assert_eq!(files(), ["litegen.db", "litegen.db-shm", "litegen.db-wal"], "while it is open");
        DatabaseStore::close(&db).await;
        assert_eq!(files(), ["litegen.db"]);
        let again = SqliteDatabase::connect(&url_in(&dir)).await.unwrap();
        assert_eq!(again.list_api_keys().await.unwrap().len(), 1);
    }

    /// A disk that is full has SQLite end a transaction by itself, and sqlx counted it as open for good. The next one was then
    /// begun as a part of another that nobody ended: whatever was written after it was answered as done, seen by nobody else,
    /// and gone with the connection, half an hour later or at the next start.
    #[tokio::test]
    async fn what_is_written_after_the_disk_was_full_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let db = SqliteDatabase::connect(&url_in(&dir)).await.unwrap();
        let beside = SqlitePool::connect(&url_in(&dir)).await.unwrap();
        // A database that may not grow is a full disk to the connection that is told so.
        let (pages,): (i64,) = sqlx::query_as("PRAGMA page_count").fetch_one(db.pool().writer()).await.unwrap();
        sqlx::query(&format!("PRAGMA max_page_count = {pages}")).execute(db.pool().writer()).await.unwrap();
        let secret = |name: &str| sqlx::query("INSERT INTO server_secrets (name, value) VALUES (?, hex(randomblob(3000)))").bind(name.to_string());

        let mut tx = db.pool().begin().await.unwrap();
        let mut full = None;
        for n in 0..50 {
            full = secret(&format!("much-{n}")).execute(&mut *tx).await.err();
            if full.is_some() {
                break;
            }
        }
        let full = full.expect("the database can't grow any more");
        assert_eq!(super::super::primary_code(&full), Some(13), "{full}");
        drop(tx);

        db.create_api_key("written", "hash", "lg-w", None, None, "read", None).await.expect("there is room again");
        let mut tx = db.pool().begin_with("BEGIN IMMEDIATE").await.expect("a transaction of its own");
        secret("in a transaction").execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
        let seen: (i64, i64) =
            sqlx::query_as("SELECT (SELECT COUNT(*) FROM api_keys), (SELECT COUNT(*) FROM server_secrets)").fetch_one(&beside).await.unwrap();
        assert_eq!(seen, (1, 1), "keys and secrets, as everybody else sees them");
        beside.begin_with("BEGIN IMMEDIATE").await.expect("nobody holds the database");
    }

    /// A disk that is full gets room again, and whoever holds the database lets go of it: neither is a fault that asking again
    /// can't mend. A table that isn't there is one.
    #[tokio::test]
    async fn a_database_that_cannot_be_written_just_now_is_away() {
        let dir = tempfile::tempdir().unwrap();
        let db = SqliteDatabase::connect(&url_in(&dir)).await.unwrap();
        let options: SqliteConnectOptions = url_in(&dir).parse().unwrap();
        let beside = SqlitePool::connect_with(options.busy_timeout(std::time::Duration::ZERO)).await.unwrap();
        let write = "INSERT INTO server_secrets (name, value) VALUES (hex(randomblob(8)), hex(randomblob(30000)))";

        let writing = db.pool().begin_with("BEGIN IMMEDIATE").await.unwrap();
        let locked = sqlx::query(write).execute(&beside).await.expect_err("somebody else writes");
        assert!(crate::db::is_away(&locked), "{locked}");
        writing.rollback().await.unwrap();

        let (pages,): (i64,) = sqlx::query_as("PRAGMA page_count").fetch_one(&beside).await.unwrap();
        let mut full = beside.acquire().await.unwrap();
        sqlx::query(&format!("PRAGMA max_page_count = {pages}")).execute(&mut *full).await.unwrap();
        let full = sqlx::query(write).execute(&mut *full).await.expect_err("there is no room");
        assert!(crate::db::is_away(&full), "{full}");

        // As when the file's disk was made read-only.
        let options: SqliteConnectOptions = url_in(&dir).parse().unwrap();
        let reading = SqlitePool::connect_with(options.read_only(true)).await.unwrap();
        let refused = sqlx::query(write).execute(&reading).await.expect_err("nothing may be written");
        assert!(crate::db::is_away(&refused), "{refused}");

        let missing = sqlx::query("SELECT 1 FROM no_such_table").execute(&beside).await.expect_err("there is none");
        assert!(!crate::db::is_away(&missing), "{missing}");
    }

    /// A statement that returns what it wrote is kept once it has come to its end, and sqlx left it at its first row. What the
    /// end said, that the disk is full, say, was passed over, and the caller told that all was well.
    #[tokio::test]
    async fn a_write_that_could_not_be_kept_says_so() {
        use crate::management::store::ManagementStore;
        let org = crate::api::middleware::DEFAULT_ORG_ID;
        let dir = tempfile::tempdir().unwrap();
        let db = SqliteDatabase::connect(&url_in(&dir)).await.unwrap();
        // One who may not commit is turned down where a full disk would be.
        db.pool().writer().acquire().await.unwrap().lock_handle().await.unwrap().set_commit_hook(|| false);
        let blocked = db.set_end_user_blocked(org, "somebody", true, chrono::Utc::now()).await;
        assert!(db.get_end_user(org, "somebody").await.unwrap().is_none(), "nothing is kept");
        blocked.expect_err("and it was said to be done");

        // A transaction whose end is turned down is over too, and leaves its connection as a full disk does. The next change
        // has another, which nobody turns down.
        let models = crate::types::OrgAllowedModels { mode: "select".into(), models: vec!["mock/image-gen".into()] };
        db.set_org_model_pool(org, &models).await.expect_err("it can't be kept");
        assert_eq!(db.models_allowed(Some(org), None).await.unwrap().0.mode, "all");
        db.set_org_model_pool(org, &models).await.expect("on another connection");
        assert_eq!(db.models_allowed(Some(org), None).await.unwrap().0.models, models.models);
    }

    /// A database that can't keep a log, now that another program is at it, is served all the same.
    #[tokio::test]
    async fn a_database_without_a_log_is_served_too() {
        let dir = tempfile::tempdir().unwrap();
        // As a litegen before the log left it.
        let db = SqliteDatabase::connect(&url_in(&dir)).await.unwrap();
        sqlx::query("PRAGMA journal_mode = DELETE").execute(db.pool().writer()).await.unwrap();
        DatabaseStore::close(&db).await;

        let another = SqlitePool::connect(&url_in(&dir)).await.unwrap();
        let tidying_up = another.begin_with("BEGIN IMMEDIATE").await.unwrap();
        let db = SqliteDatabase::connect(&url_in(&dir)).await.expect("it starts");
        let mode = async || sqlx::query_scalar::<_, String>("PRAGMA journal_mode").fetch_one(db.pool().writer()).await.unwrap();
        assert_eq!(mode().await, "delete");
        tidying_up.commit().await.unwrap();
        db.create_api_key("written", "hash", "lg-w", None, None, "read", None).await.unwrap();
        assert_eq!(db.list_api_keys().await.unwrap().len(), 1);
        DatabaseStore::close(&db).await;
        another.close().await;

        let db = SqliteDatabase::connect(&url_in(&dir)).await.unwrap();
        let mode: String = sqlx::query_scalar("PRAGMA journal_mode").fetch_one(db.pool().writer()).await.unwrap();
        assert_eq!(mode, "wal", "from the next start on it keeps one");
    }
}
