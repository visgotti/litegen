//! The connections to a Postgres database.
//!
//! **Which are well.** sqlx asks a connection whether it is well each time it hands it out, and every statement is two round
//! trips. Here one that answered a moment ago is taken at its word, until one of them turns out to be gone: the server was
//! started anew, or another took its place. Those that were idle by then are asked first, so what a restart costs is one
//! statement, not one for each connection. They are asked whether their server takes writes too: after a failover the old one may
//! go on answering without, and is left for whoever has taken its place.
//!
//! **Every wait has an end.** Some failovers and firewalls drop a connection without a word: nobody answers on it any more,
//! and it looks alive for a quarter of an hour, or for good. What was asked on it waited as long, and ten such statements were
//! all the connections there are. So whoever has waited for [`StatementLimits::patience`] has the server asked, on a connection
//! of its own, whether it is at work for theirs. Where it isn't, no answer will come: the statement fails, its connection
//! is closed, and another takes its place. What really takes long is left to its time.
//!
//! There is one way to a connection, [`Connection`], so all of this holds for whatever is asked: in a transaction as well, and
//! while a connection goes back to the others, where sqlx waits without an end too. Each has a [`Place`], which knows which of the
//! server's processes is at its other end: what others ask meanwhile, word for word the same maybe, says nothing of this one.

use std::future::Future;
use std::ops::{Deref, DerefMut};
use std::pin::pin;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use futures::future::BoxFuture;
use futures::stream::{self, BoxStream};
use futures::{FutureExt, SinkExt, StreamExt, TryStreamExt};
use sqlx::pool::PoolConnection;
use sqlx::postgres::{PgConnectOptions, PgConnection, PgPool, PgPoolOptions, PgQueryResult, PgRow, PgStatement, PgTypeInfo, Postgres};
use sqlx::{Connection as _, Describe, Either, Error, Execute, Executor};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::time::{timeout, timeout_at, Instant};

use super::StatementLimits;
use crate::db::{is_away, lost_connection, no_connection, PoolUse};

/// How long a connection may lie idle and be taken without a word: for all that one request asks in turn. After more than that
/// it is asked first, for one round trip: a write that goes into a connection that was lost meanwhile is lost too, or nobody
/// knows.
const FRESH: Duration = Duration::from_secs(1);

/// How often somebody looks whether a server that has been away for long is back, or whether another has taken the place of one that
/// takes no writes.
const LOOK_EVERY: Duration = Duration::from_secs(1);

#[derive(Debug, Clone)]
pub(crate) struct Connections {
    places: Arc<Places>,
    server: Arc<Server>,
}

/// Room for one connection: a pool of one.
#[derive(Debug, Clone)]
struct Place {
    pool: PgPool,
    /// The server's process at the other end of the connection.
    process: Arc<AtomicI32>,
}

/// One for each connection that there may be, taken in turn. Whoever has one waits for nothing but the server.
#[derive(Debug)]
struct Places {
    all: Vec<Place>,
    /// Those that nobody has. The one that came back last goes first, so that no more connections are kept open than are needed.
    free: Mutex<Vec<Place>>,
    turns: Arc<Semaphore>,
}

/// A place that somebody has, until this is dropped.
#[derive(Debug)]
struct Taken {
    place: Place,
    places: Arc<Places>,
    _turn: OwnedSemaphorePermit,
}

impl Drop for Taken {
    fn drop(&mut self) {
        self.places.free.lock().unwrap_or_else(PoisonError::into_inner).push(self.place.clone());
    }
}

impl Places {
    /// One of them, once it is somebody's turn.
    async fn take(self: &Arc<Self>, by: Instant) -> Result<Taken, Error> {
        let turn = timeout_at(by, self.turns.clone().acquire_owned()).await.map_err(|_| Error::PoolTimedOut)?.map_err(|_| Error::PoolClosed)?;
        let place = self.free.lock().unwrap_or_else(PoisonError::into_inner).pop().expect("there is one for each turn");
        Ok(Taken { place, places: self.clone(), _turn: turn })
    }
}

/// What these connections know of their server together.
struct Server {
    options: PgConnectOptions,
    /// In the name of each of them, by which the server's list of all connections tells them from everybody else's.
    mark: String,
    limits: StatementLimits,
    /// When it last showed that those that lie idle may be of no more use: one of them was gone.
    lost: Mutex<Option<std::time::Instant>>,
    /// Since when no new one could be made, and when that was last tried.
    away: Mutex<Option<(Instant, Instant)>>,
    /// When the last new one was made, and whether its server took writes.
    newest: Mutex<Option<(Instant, bool)>>,
    /// When the server was last asked which of its processes are at work for them, and what it said.
    at_work: tokio::sync::Mutex<Option<(Instant, Option<Vec<i32>>)>>,
}

/// Without how to reach it, which holds the password.
impl std::fmt::Debug for Server {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Server").field("mark", &self.mark).finish_non_exhaustive()
    }
}

fn no_answer() -> Error {
    Error::Io(std::io::Error::new(std::io::ErrorKind::TimedOut, "Postgres no longer answers on this connection"))
}

/// Whether the server at the other end of `connection` takes writes. One doesn't when its disk is nearly full, where somebody manages
/// it, or when it is a standby: after a failover the old one, whose place another has taken.
pub(super) async fn takes_writes(connection: impl Executor<'_, Database = Postgres>) -> Result<bool, Error> {
    sqlx::query_scalar(concat!("SELECT ", takes_writes!())).fetch_one(connection).await
}

impl Server {
    /// Whether the connection that `e` came on is of no more use.
    fn has_done_with(&self, e: &Error) -> bool {
        let takes_no_writes = e.as_database_error().and_then(|e| e.code()).as_deref() == Some("25006");
        lost_connection(e) && (!takes_no_writes || self.another_may())
    }

    /// Whether a connection to a server that takes no writes is left for a new one. Not where the last that was made, a moment ago, led
    /// to such a one as well: whoever only reads can go on with what there is.
    fn another_may(&self) -> bool {
        self.newest.lock().unwrap_or_else(PoisonError::into_inner).is_none_or(|(made, takes_writes)| takes_writes || made.elapsed() > LOOK_EVERY)
    }

    /// Remember what a new connection says of its server. Where the last one led to a server that took no writes, and this one's does,
    /// another has taken its place, and those that lie idle may lead to the old one.
    fn made(&self, takes_writes: bool) {
        let last = self.newest.lock().unwrap_or_else(PoisonError::into_inner).replace((Instant::now(), takes_writes));
        if takes_writes && last.is_some_and(|(_, took_them)| !took_them) {
            self.lost_one();
        }
    }

    /// Remember that a connection is gone, if that is what `e` says.
    fn note(&self, e: &Error) {
        if self.has_done_with(e) {
            self.lost_one();
        }
    }

    fn lost_one(&self) {
        *self.lost.lock().unwrap_or_else(PoisonError::into_inner) = Some(std::time::Instant::now());
    }

    /// Whether one was found to be gone while another lay idle that has done so for `idle`.
    fn lost_one_while_idle(&self, idle: Duration) -> bool {
        self.lost.lock().unwrap_or_else(PoisonError::into_inner).is_some_and(|at| at.elapsed() < idle)
    }

    /// How long the server may take where it has nothing to do but answer.
    fn at_once(&self) -> Duration {
        self.limits.patience / 2
    }

    /// How long a new connection is worth waiting for: until the server has been away for as long as anybody waits. From then on
    /// whoever comes is told at once (`None`), but for one each second, who finds out when it is back.
    fn worth_waiting(&self) -> Option<Duration> {
        let mut away = self.away.lock().unwrap_or_else(PoisonError::into_inner);
        let Some((since, tried)) = away.as_mut() else { return Some(self.limits.connection) };
        let left = self.limits.connection.saturating_sub(since.elapsed());
        if !left.is_zero() {
            return Some(left);
        }
        if tried.elapsed() < LOOK_EVERY {
            return None;
        }
        *tried = Instant::now();
        Some(self.at_once())
    }

    /// Remember that no connection could be made since `began`.
    fn found_nobody(&self, began: Instant) {
        let mut away = self.away.lock().unwrap_or_else(PoisonError::into_inner);
        let since = away.map_or(began, |(since, _)| since);
        *away = Some((since, Instant::now()));
    }

    fn found_somebody(&self) {
        *self.away.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// `answer`, for which somebody waits who asked something of the server's `process`. Or an error, as of any connection that is
    /// lost, once it is plain that none will come.
    async fn answer<T>(&self, process: i32, answer: impl Future<Output = Result<T, Error>>) -> Result<T, Error> {
        let mut answer = pin!(answer);
        let asked = Instant::now();
        let (mut patience, mut nobody) = (self.limits.patience, false);
        let answer = loop {
            if let Ok(answer) = timeout(patience, &mut answer).await {
                // Whatever goes wrong between the two of them is about their connection.
                break answer.map_err(|e| if let Error::Protocol(said) = e { std::io::Error::other(said).into() } else { e });
            }
            // Where nobody can say: for as long as the server might be, by its own limit.
            let might_be = || asked.elapsed() < self.limits.statement + self.limits.patience;
            if self.is_at_work(process).await.unwrap_or_else(might_be) {
                (patience, nobody) = (self.limits.patience, false);
            } else if !nobody {
                // The answer may have been on its way just then, or a long statement on its way there.
                (patience, nobody) = (self.at_once(), true);
            } else {
                let waited = asked.elapsed().as_secs();
                tracing::warn!(
                    "a connection to Postgres hasn't answered for {waited} s, and the server isn't at work for it: it is closed, and another takes its place"
                );
                break Err(no_answer());
            }
        };
        answer.inspect_err(|e| self.note(e))
    }

    /// Whether the server's `process` is at work for whoever waits for it. `None` where nobody can say.
    async fn is_at_work(&self, process: i32) -> Option<bool> {
        let wondered = Instant::now();
        // One asks for all who wonder: more connections may be more than the server takes.
        let mut said = self.at_work.lock().await;
        if said.as_ref().is_none_or(|(asked, _)| *asked < wondered) {
            *said = Some((Instant::now(), self.who_is_at_work().await));
        }
        said.as_ref().and_then(|(_, said)| said.as_ref()).map(|at_work| at_work.contains(&process))
    }

    /// Those of the server's processes that are at work for these connections, as it says itself: none where nobody can reach it,
    /// and none that waits for its connection to take the answer. `None` where it doesn't say.
    async fn who_is_at_work(&self) -> Option<Vec<i32>> {
        let asking = async {
            let mut own = PgConnection::connect_with(&self.options).await?;
            let shown: Vec<(bool, i32)> = sqlx::query_as(
                "SELECT pid = pg_backend_pid(), pid FROM pg_stat_activity \
                 WHERE state = 'active' AND wait_event_type IS DISTINCT FROM 'Client' AND position($1 IN application_name) > 0",
            )
            .bind(&self.mark)
            .fetch_all(&mut own)
            .await?;
            _ = own.close().await;
            Ok(shown)
        };
        match timeout(self.at_once(), asking).await {
            Ok(Ok(shown)) => {
                let (own, others): (Vec<_>, Vec<_>) = shown.into_iter().partition(|(own, _)| *own);
                // One that doesn't show who asks shows nobody (`track_activities`).
                (!own.is_empty()).then(|| others.into_iter().map(|(_, process)| process).collect())
            }
            // It is there, and takes no more connections, say.
            Ok(Err(Error::Database(_))) => None,
            Ok(Err(_)) | Err(_) => Some(Vec::new()),
        }
    }
}

impl Connections {
    /// The use that is made of them.
    pub(crate) fn in_use(&self) -> PoolUse {
        let each = self.places.all.iter().map(|place| crate::db::pool_use(&place.pool));
        each.fold(PoolUse::default(), |all, one| PoolUse { open: all.open + one.open, idle: all.idle + one.idle, most: all.most + one.most })
    }

    /// `most` of them at a time, to the server of `options`, which holds them to `limits`. The first is made now.
    pub(super) async fn open(most: u32, options: PgConnectOptions, limits: StatementLimits) -> Result<Self, Error> {
        let mark = uuid::Uuid::new_v4().simple().to_string().split_off(20);
        // Postgres keeps 63 bytes of a name.
        let name = options.get_application_name().unwrap_or("litegen").to_string();
        let options = options.application_name(&format!("{} {mark}", &name[..name.floor_char_boundary(50)]));
        let server = Arc::new(Server {
            options: options.clone(),
            mark,
            limits,
            lost: Mutex::default(),
            away: Mutex::default(),
            newest: Mutex::default(),
            at_work: Default::default(),
        });
        let all: Vec<Place> = (0..most).map(|_| Self::place(&server)).collect();
        let places = Arc::new(Places { free: Mutex::new(all.clone()), turns: Arc::new(Semaphore::new(all.len())), all });
        let connections = Self { places, server };
        drop(connections.acquire().await?);
        Ok(connections)
    }

    fn place(server: &Arc<Server>) -> Place {
        let process = Arc::new(AtomicI32::default());
        let (new, known, its) = (server.clone(), server.clone(), process.clone());
        let pool = PgPoolOptions::new()
            .max_connections(1)
            .acquire_timeout(server.limits.connection)
            .test_before_acquire(false)
            .after_connect(move |connection, _| {
                let (new, its) = (new.clone(), its.clone());
                Box::pin(async move {
                    let (process, takes_writes) = new.limits.apply(connection).await?;
                    its.store(process, Ordering::Relaxed);
                    new.made(takes_writes);
                    Ok(())
                })
            })
            .before_acquire(move |connection, meta| {
                let ask = meta.idle_for > FRESH || known.lost_one_while_idle(meta.idle_for);
                let known = known.clone();
                Box::pin(async move {
                    if !ask {
                        return Ok(true);
                    }
                    let takes_writes = timeout(known.at_once(), takes_writes(connection)).await.unwrap_or_else(|_| Err(no_answer()));
                    // An error, as a `false`, has the pool open another in its place.
                    Ok(takes_writes.inspect_err(|e| known.note(e))? || !known.another_may())
                })
            })
            .connect_lazy_with(server.options.clone());
        Place { pool, process }
    }

    /// One of them, once it is somebody's turn, or a new one.
    async fn acquire(&self) -> Result<Connection, Error> {
        let by = Instant::now() + self.server.limits.connection;
        let taken = self.places.take(by).await?;
        let (mut why, mut pause) = (Error::PoolTimedOut, Duration::from_millis(10));
        loop {
            let began = Instant::now();
            // One that is there is used whatever became of the last try to make another.
            let is_there = taken.place.pool.num_idle() > 0;
            let worth = if is_there { Some(self.server.limits.connection) } else { self.server.worth_waiting() };
            // A server that is silent may take a new connection and say nothing on it, long after another has taken its place. So
            // each try has an end, and the next goes to whoever is there by then.
            let Some(until) = worth.map(|worth| by.min(began + worth.min(self.server.limits.patience))).filter(|until| *until > began) else { return Err(why) };
            match timeout_at(until, taken.place.pool.acquire()).await {
                Ok(Ok(held)) => {
                    self.server.found_somebody();
                    let process = taken.place.process.load(Ordering::Relaxed);
                    return Ok(Connection {
                        held: Some(held),
                        taken: Some(taken),
                        process,
                        server: self.server.clone(),
                        in_transaction: false,
                        course: Course::default(),
                    });
                }
                Ok(Err(Error::PoolClosed)) => return Err(Error::PoolClosed),
                Ok(Err(e)) => {
                    why = no_connection(&e);
                    if matches!(e, Error::Database(_)) && !is_away(&e) {
                        // Somebody is there, and turns litegen away: its password is no longer good, say.
                        return Err(why);
                    }
                    // Whoever stands before the server takes a connection and closes it while nobody is behind.
                    tokio::time::sleep(pause).await;
                    pause = (pause * 2).min(LOOK_EVERY);
                }
                Err(_) => {}
            }
            self.server.found_nobody(began);
        }
    }

    pub(crate) async fn begin(&self) -> Result<Transaction, Error> {
        self.begin_with("BEGIN").await
    }

    /// A transaction begun with `statement`. Nothing is lost when its connection turns out to be gone, so it takes another.
    pub(crate) async fn begin_with(&self, statement: &'static str) -> Result<Transaction, Error> {
        match self.begin_on_one(statement).await {
            Err(e) if lost_connection(&e) => self.begin_on_one(statement).await,
            begun => begun,
        }
    }

    async fn begin_on_one(&self, statement: &'static str) -> Result<Transaction, Error> {
        let mut connection = self.acquire().await?;
        // Before the server hears of it: whoever asked for it may leave before the answer.
        connection.in_transaction = true;
        connection.execute(statement).await?;
        Ok(Transaction(connection))
    }

    pub(crate) async fn close(&self) {
        futures::future::join_all(self.places.all.iter().map(|place| place.pool.close())).await;
    }

    /// Tests only: how many there are.
    #[cfg(test)]
    pub(crate) fn size(&self) -> u32 {
        self.in_use().open
    }
}

/// One of the connections, for as long as somebody asks something on it. Whoever lets go of it needs to see to nothing: it goes
/// back to the others by itself.
#[derive(Debug)]
pub(crate) struct Connection {
    /// Until it goes back.
    held: Option<PoolConnection<Postgres>>,
    /// Kept until it is back.
    taken: Option<Taken>,
    /// Which of the server's processes is at its other end.
    process: i32,
    server: Arc<Server>,
    /// Whether a transaction may be open on it.
    in_transaction: bool,
    course: Course,
}

/// How it has gone with what a connection was asked.
#[derive(Debug, Default)]
struct Course {
    /// Whether the server has turned something down, after which it keeps nothing of a transaction.
    refused: bool,
    /// Whether it is of no more use.
    gone: bool,
}

/// Somebody who has asked something, and waits.
struct Waiting<'c> {
    server: &'c Server,
    process: i32,
    course: &'c mut Course,
}

impl Connection {
    /// Where to ask, and who waits for the answers.
    fn ask(&mut self) -> (&mut PgConnection, Waiting<'_>) {
        let held = self.held.as_mut().expect("it goes back when it is dropped");
        (held, Waiting { server: &self.server, process: self.process, course: &mut self.course })
    }
}

impl Waiting<'_> {
    /// `answer`, one of several maybe.
    async fn next<T>(&mut self, answer: impl Future<Output = Result<T, Error>>) -> Result<T, Error> {
        let answer = self.server.answer(self.process, answer).await;
        if let Err(e) = &answer {
            self.course.gone |= self.server.has_done_with(e);
            self.course.refused |= matches!(e, Error::Database(_));
        }
        answer
    }

    /// `answer`, which is all there is.
    async fn whole<T>(mut self, answer: impl Future<Output = Result<T, Error>>) -> Result<T, Error> {
        self.next(answer).await
    }
}

impl Drop for Connection {
    /// Back to the others, once nothing is left open on it. What was asked and not waited for is waited for here.
    fn drop(&mut self) {
        let Some(mut held) = self.held.take() else { return };
        let course = std::mem::take(&mut self.course);
        let runtime = tokio::runtime::Handle::try_current().ok().filter(|_| !course.gone);
        // Closed on the spot, without a word to a server that wouldn't hear it.
        let Some(runtime) = runtime else { return drop(held.detach()) };
        let (server, process, in_transaction, taken) = (self.server.clone(), self.process, self.in_transaction, self.taken.take());
        runtime.spawn(async move {
            let _taken = taken;
            if in_transaction && server.answer(process, held.execute("ROLLBACK")).await.is_err() {
                return drop(held.detach());
            }
            _ = server.answer(process, held.return_to_pool().map(Ok)).await;
        });
    }
}

/// A transaction on one of the connections. Unless it is committed it is rolled back, wherever whoever began it leaves.
#[derive(Debug)]
pub(crate) struct Transaction(Connection);

impl Transaction {
    /// Keep what was written in it. Whoever is told that it is kept can rely on it.
    pub(crate) async fn commit(self) -> Result<(), Error> {
        if self.0.course.refused {
            // Postgres would roll back, and answer as if all were well.
            return Err(Error::Protocol("a statement of the transaction failed, so nothing of it can be kept".into()));
        }
        self.end("COMMIT").await
    }

    pub(crate) async fn rollback(self) -> Result<(), Error> {
        self.end("ROLLBACK").await
    }

    async fn end(mut self, statement: &'static str) -> Result<(), Error> {
        self.0.execute(statement).await?;
        self.0.in_transaction = false;
        Ok(())
    }
}

impl Deref for Transaction {
    type Target = Connection;
    fn deref(&self) -> &Connection {
        &self.0
    }
}

impl DerefMut for Transaction {
    fn deref_mut(&mut self) -> &mut Connection {
        &mut self.0
    }
}

impl<'c> Executor<'c> for &'c mut Connection {
    type Database = Postgres;

    fn fetch_many<'e, 'q: 'e, E>(self, query: E) -> BoxStream<'e, Result<Either<PgQueryResult, PgRow>, Error>>
    where
        'c: 'e,
        E: 'q + Execute<'q, Postgres>,
    {
        let (connection, waiting) = self.ask();
        stream::try_unfold((connection.fetch_many(query), waiting), |(mut answers, mut waiting)| async move {
            let answer = waiting.next(answers.try_next()).await?;
            Ok(answer.map(|answer| (answer, (answers, waiting))))
        })
        .boxed()
    }

    fn fetch_optional<'e, 'q: 'e, E>(self, query: E) -> BoxFuture<'e, Result<Option<PgRow>, Error>>
    where
        'c: 'e,
        E: 'q + Execute<'q, Postgres>,
    {
        let (connection, waiting) = self.ask();
        Box::pin(waiting.whole(connection.fetch_optional(query)))
    }

    fn prepare_with<'e, 'q: 'e>(self, sql: &'q str, parameters: &'e [PgTypeInfo]) -> BoxFuture<'e, Result<PgStatement<'q>, Error>>
    where
        'c: 'e,
    {
        let (connection, waiting) = self.ask();
        Box::pin(waiting.whole(connection.prepare_with(sql, parameters)))
    }

    fn describe<'e, 'q: 'e>(self, sql: &'q str) -> BoxFuture<'e, Result<Describe<Postgres>, Error>>
    where
        'c: 'e,
    {
        let (connection, waiting) = self.ask();
        Box::pin(waiting.whole(connection.describe(sql)))
    }
}

impl<'p> Executor<'p> for &'_ Connections {
    type Database = Postgres;

    fn fetch_many<'e, 'q: 'e, E>(self, query: E) -> BoxStream<'e, Result<Either<PgQueryResult, PgRow>, Error>>
    where
        'p: 'e,
        E: 'q + Execute<'q, Postgres>,
    {
        let connections = self.clone();
        // The rows come through here one at a time, since a stream can't keep both them and the connection that they borrow.
        let (mut tell, told) = futures::channel::mpsc::channel(0);
        let asking = async move {
            let asked = async {
                let mut connection = connections.acquire().await?;
                let mut answers = connection.fetch_many(query);
                while let Some(answer) = answers.try_next().await? {
                    if tell.send(Ok(answer)).await.is_err() {
                        break;
                    }
                }
                Ok(())
            };
            if let Err(e) = asked.await {
                _ = tell.send(Err(e)).await;
            }
        };
        stream::select(told, asking.into_stream().filter_map(|()| async { None })).boxed()
    }

    fn fetch_optional<'e, 'q: 'e, E>(self, query: E) -> BoxFuture<'e, Result<Option<PgRow>, Error>>
    where
        'p: 'e,
        E: 'q + Execute<'q, Postgres>,
    {
        let connections = self.clone();
        Box::pin(async move { connections.acquire().await?.fetch_optional(query).await })
    }

    fn prepare_with<'e, 'q: 'e>(self, sql: &'q str, parameters: &'e [PgTypeInfo]) -> BoxFuture<'e, Result<PgStatement<'q>, Error>>
    where
        'p: 'e,
    {
        let connections = self.clone();
        Box::pin(async move { connections.acquire().await?.prepare_with(sql, parameters).await })
    }

    fn describe<'e, 'q: 'e>(self, sql: &'q str) -> BoxFuture<'e, Result<Describe<Postgres>, Error>>
    where
        'p: 'e,
    {
        let connections = self.clone();
        Box::pin(async move { connections.acquire().await?.describe(sql).await })
    }
}
