//! The connections to a SQLite database: one for everything that writes, and some that read beside it.
//!
//! SQLite takes one writer at a time and has no queue for the others: each asks again and again whether it may, and gives up
//! after five seconds (`database is locked`), whatever it had to write. So whoever writes waits here, for the one connection
//! that does, in the order they came. Which connection a statement takes is read off the statement: nobody has to know.
//!
//! The database keeps a write-ahead log, with which nobody who reads holds up the one who writes, nor the other way round.

use futures::future::BoxFuture;
use futures::stream::BoxStream;
use sqlx::sqlite::{Sqlite, SqliteConnectOptions, SqlitePool, SqlitePoolOptions, SqliteQueryResult, SqliteRow, SqliteStatement, SqliteTypeInfo};
use sqlx::{Describe, Either, Execute, Executor, Transaction};

/// So many read at a time.
const READERS: u32 = 10;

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
        let pool = |most| SqlitePoolOptions::new().max_connections(most).acquire_timeout(crate::db::WAIT_FOR_A_CONNECTION);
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
        if only_reads(sql) { &self.readers } else { &self.writer }
    }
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
        self.of(query.sql()).fetch_optional(query)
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
