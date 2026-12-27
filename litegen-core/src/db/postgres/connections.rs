//! The connections to a Postgres database.
//!
//! sqlx asks a connection whether it is well each time it hands it out, and every statement is two round trips. Here one that
//! answered a moment ago is taken at its word, until one of them turns out to be gone: the server was started anew, or another
//! took its place. Those that were idle by then are asked first, so what a restart costs is one statement, not one for each
//! connection.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use futures::future::BoxFuture;
use futures::stream::BoxStream;
use futures::{StreamExt, TryFutureExt, TryStreamExt};
use sqlx::postgres::{PgPool, PgPoolOptions, PgQueryResult, PgRow, PgStatement, PgTypeInfo, Postgres};
use sqlx::{Connection, Describe, Either, Execute, Executor, Transaction};

/// How long a connection may lie idle and be taken without a word. A firewall that drops idle connections waits for minutes.
const FRESH: Duration = Duration::from_secs(30);

#[derive(Debug, Clone)]
pub(crate) struct Connections {
    pool: PgPool,
    lost: Lost,
}

/// When one of them was last found to be gone.
#[derive(Debug, Clone, Default)]
struct Lost(Arc<Mutex<Option<Instant>>>);

impl Lost {
    /// Remember it, if that is what `e` says.
    fn note(&self, e: &sqlx::Error) -> bool {
        let gone = crate::db::lost_connection(e);
        if gone {
            *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(Instant::now());
        }
        gone
    }

    /// Whether that was while one lay idle that has done so for `idle`.
    fn while_idle(&self, idle: Duration) -> bool {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).is_some_and(|at| at.elapsed() < idle)
    }
}

impl Connections {
    /// The use that is made of them.
    pub(crate) fn in_use(&self) -> crate::db::PoolUse {
        crate::db::pool_use(&self.pool)
    }

    /// Those that `pool` makes to the server of `options`.
    pub(super) async fn open(pool: PgPoolOptions, options: sqlx::postgres::PgConnectOptions) -> Result<Self, sqlx::Error> {
        let lost = Lost::default();
        let known = lost.clone();
        let pool = pool
            .test_before_acquire(false)
            .before_acquire(move |connection, meta| {
                let ask = meta.idle_for > FRESH || known.while_idle(meta.idle_for);
                Box::pin(async move {
                    if ask {
                        // An error has the pool open another in its place.
                        connection.ping().await?;
                    }
                    Ok(true)
                })
            })
            .connect_with(options)
            .await?;
        Ok(Self { pool, lost })
    }

    pub(crate) async fn begin(&self) -> Result<Transaction<'static, Postgres>, sqlx::Error> {
        self.begin_with("BEGIN").await
    }

    /// A transaction begun with `statement`. Nothing is lost when its connection turns out to be gone, so it takes another.
    pub(crate) async fn begin_with(&self, statement: &'static str) -> Result<Transaction<'static, Postgres>, sqlx::Error> {
        match self.pool.begin_with(statement).await {
            Err(e) if self.lost.note(&e) => self.pool.begin_with(statement).await,
            begun => begun,
        }
    }

    pub(crate) async fn close(&self) {
        self.pool.close().await;
    }

    /// Tests only: how many there are.
    #[cfg(test)]
    pub(crate) fn size(&self) -> u32 {
        self.pool.size()
    }
}

impl<'p> Executor<'p> for &'_ Connections {
    type Database = Postgres;

    fn fetch_many<'e, 'q: 'e, E>(self, query: E) -> BoxStream<'e, Result<Either<PgQueryResult, PgRow>, sqlx::Error>>
    where
        'p: 'e,
        E: 'q + Execute<'q, Postgres>,
    {
        let lost = self.lost.clone();
        self.pool.fetch_many(query).inspect_err(move |e| _ = lost.note(e)).boxed()
    }

    fn fetch_optional<'e, 'q: 'e, E>(self, query: E) -> BoxFuture<'e, Result<Option<PgRow>, sqlx::Error>>
    where
        'p: 'e,
        E: 'q + Execute<'q, Postgres>,
    {
        let lost = self.lost.clone();
        Box::pin(self.pool.fetch_optional(query).inspect_err(move |e| _ = lost.note(e)))
    }

    fn prepare_with<'e, 'q: 'e>(self, sql: &'q str, parameters: &'e [PgTypeInfo]) -> BoxFuture<'e, Result<PgStatement<'q>, sqlx::Error>>
    where
        'p: 'e,
    {
        self.pool.prepare_with(sql, parameters)
    }

    fn describe<'e, 'q: 'e>(self, sql: &'q str) -> BoxFuture<'e, Result<Describe<Postgres>, sqlx::Error>>
    where
        'p: 'e,
    {
        self.pool.describe(sql)
    }
}
