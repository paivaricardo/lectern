// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The door of the library: `Library`, cheap to clone, opens a database
//! (a file, or one in memory), brings it to the latest migration and runs
//! closures with the `Connection` on a thread of its own, reached through a
//! channel; and `From<rusqlite::Error>` for [`LibraryError`]. Written by
//! TAR-038.
//!
//! Each module of the library writes its own SQL in a closure that
//! [`Library::call`] runs on the database's thread, one call at a time, in
//! the order the calls arrive; the caller's task waits for the answer
//! without blocking the async runtime. Inside the closure, `?` turns a
//! `rusqlite` error into a [`LibraryError`]:
//!
//! ```
//! use lectern_core::library::connection::Library;
//! use lectern_core::library::LibraryError;
//!
//! async fn count_items(library: &Library) -> Result<i64, LibraryError> {
//!     library
//!         .call(|connection| {
//!             Ok(connection.query_row("SELECT count(*) FROM items", [], |row| row.get(0))?)
//!         })
//!         .await
//! }
//! ```
//!
//! A call that needs several statements to succeed or fail together opens
//! a transaction on the connection (`Connection::transaction`), which rolls
//! back when it is dropped without a commit. No transaction outlives its
//! call: one begun by hand and left open is rolled back too.

use std::panic::{self, AssertUnwindSafe};
use std::path::Path;
use std::sync::Arc;
use std::thread::{self, JoinHandle};

use rusqlite::{ffi, Connection};
use tokio::sync::{mpsc, oneshot, watch};

use super::{schema, LibraryError};

/// How many calls can wait for the database's thread; one more waits for
/// room before it is queued.
const QUEUE: usize = 64;

/// The name of the database's thread, as debuggers and `top -H` show it.
const THREAD_NAME: &str = "lectern-library";

/// A call queued for the database's thread; it sends its own answer.
type Job = Box<dyn FnOnce(&mut Connection) + Send>;

/// The library's database, open on a thread of its own.
///
/// Cheap to clone: every clone reaches the same thread and the same
/// connection. When the last clone is dropped, the thread runs the calls
/// already queued, closes the connection and ends; that drop waits for it,
/// so the file is whole and closed when the drop returns.
#[derive(Debug, Clone)]
pub struct Library {
    // Fields drop in this order: the channel closes before the last drop
    // waits for the thread, which ends when the channel is closed.
    jobs: mpsc::Sender<Job>,
    #[expect(dead_code, reason = "held for its drop, which waits for the thread")]
    thread: Arc<Thread>,
    /// Told when the thread has closed the connection.
    ended: watch::Receiver<bool>,
}

/// The end of the database's thread, to wait for: see [`Library::ended`]. It
/// does not keep the library open.
#[derive(Debug, Clone)]
pub struct Ended(watch::Receiver<bool>);

impl Ended {
    /// Waits until the last clone of the library is gone and the connection is
    /// closed, so that the file is free. Also ends if the thread is gone
    /// without saying so.
    pub async fn wait(mut self) {
        let _ = self.0.wait_for(|ended| *ended).await;
    }
}

impl Library {
    /// Opens the database in the file at `path`, creating it if there is
    /// none, and brings it to the latest migration. Its folder must exist.
    ///
    /// The file is in WAL mode. Fails with [`LibraryError::Migration`] when
    /// the database is newer than this Lectern, or a migration fails, and
    /// with [`LibraryError::Sqlite`] when SQLite cannot open the file, it is
    /// not a database, or another connection keeps it locked for longer than
    /// SQLite waits (five seconds).
    ///
    /// Dropping the future gives up without waiting: the thread finishes
    /// the opening by itself, then closes the file, so the file may still be
    /// open, or closing, for a while after that.
    ///
    /// A new file must not be opened for the first time twice at once: both
    /// openings can find it empty, and the second then fails with
    /// [`LibraryError::Migration`], since the tables are already there.
    /// Lectern runs as a single instance and opens its library once, so
    /// nothing guards against it.
    pub async fn open(path: impl AsRef<Path>) -> Result<Self, LibraryError> {
        let path = path.as_ref().to_owned();
        Self::start(move || Connection::open(path)).await
    }

    /// Opens an empty database in memory, at the latest migration, for the
    /// tests. It is gone when the last clone is dropped.
    pub async fn open_in_memory() -> Result<Self, LibraryError> {
        Self::start(Connection::open_in_memory).await
    }

    /// Runs `f` with the connection on the database's thread, after the
    /// calls queued before it, and returns its result.
    ///
    /// The foreign keys are on. Once queued, the call runs even if the
    /// caller stops waiting for it.
    ///
    /// `f` must never wait for another call to the same library, nor for an
    /// async task: it deadlocks. The calls run one at a time, so the other
    /// one would wait for `f` to end, and a task may be waiting for the
    /// library in its turn. Fetch what `f` needs before the call, and use
    /// its answer after.
    ///
    /// Fails with the error of `f`; with [`LibraryError::Statement`] when
    /// `f` succeeds but leaves a transaction open, which is rolled back; and
    /// with [`LibraryError::Closed`] when the thread does not answer: it has
    /// stopped, or `f` panicked (its open transaction is rolled back, and
    /// the library goes on).
    pub async fn call<T, F>(&self, f: F) -> Result<T, LibraryError>
    where
        F: FnOnce(&mut Connection) -> Result<T, LibraryError> + Send + 'static,
        T: Send + 'static,
    {
        let (answer, answered) = oneshot::channel();
        let job: Job = Box::new(move |connection| {
            let mut result = f(connection);
            // Rolled back before the answer: the call's writes are gone, so
            // it cannot answer that all went well.
            if roll_back(connection) && result.is_ok() {
                result = Err(LibraryError::Statement);
            }
            // `send` gives the result back when the caller stopped waiting:
            // nobody else will see its error.
            match answer.send(result) {
                Ok(()) => {}
                Err(Ok(_)) => tracing::trace!("a call to the library ended after its caller left"),
                Err(Err(error)) => {
                    tracing::warn!(%error, "a call to the library failed after its caller left");
                }
            }
        });
        self.jobs
            .send(job)
            .await
            .map_err(|_| LibraryError::Closed)?;
        answered.await.map_err(|_| LibraryError::Closed)?
    }

    /// The end of the database's thread, which comes when the last clone of
    /// the library is dropped: wait for it **after** dropping the clones one
    /// holds, to know that the file is free. A clone that is held while
    /// waiting makes it wait for ever.
    pub fn ended(&self) -> Ended {
        Ended(self.ended.clone())
    }

    /// Starts the database's thread, which opens the connection with `open`
    /// and readies it, then answers the calls.
    async fn start<O>(open: O) -> Result<Self, LibraryError>
    where
        O: FnOnce() -> rusqlite::Result<Connection> + Send + 'static,
    {
        let (jobs, queue) = mpsc::channel(QUEUE);
        let (ready, readied) = oneshot::channel();
        let (says_ended, ended) = watch::channel(false);
        let handle = thread::Builder::new()
            .name(THREAD_NAME.to_owned())
            .spawn(
                move || match open().map_err(LibraryError::from).and_then(prepare) {
                    Ok(connection) => {
                        // A caller that gave up dropped the channel too: then
                        // the connection closes at once.
                        let _ = ready.send(Ok(()));
                        serve(connection, queue);
                        says_ended.send_replace(true);
                    }
                    Err(error) => {
                        let _ = ready.send(Err(error));
                    }
                },
            )
            .map_err(|error| {
                tracing::error!(kind = ?error.kind(), "the library's thread could not start");
                LibraryError::Closed
            })?;
        // A caller that stops waiting here drops the channel and the handle,
        // not a `Library`: the thread is left to end by itself, and nobody
        // waits for an opening that may be held up by a lock.
        readied.await.map_err(|_| {
            tracing::error!("the library's thread stopped before the database was open");
            LibraryError::Closed
        })??;
        Ok(Self {
            jobs,
            thread: Arc::new(Thread(Some(handle))),
            ended,
        })
    }
}

/// The database's thread, waited for when the last [`Library`] is dropped.
#[derive(Debug)]
struct Thread(Option<JoinHandle<()>>);

impl Drop for Thread {
    fn drop(&mut self) {
        let Some(handle) = self.0.take() else {
            return;
        };
        // A call that held the last clone drops it on the database's own
        // thread, which cannot wait for itself; it ends once the call
        // returns, as the channel is closed.
        if handle.thread().id() == thread::current().id() {
            return;
        }
        if handle.join().is_err() {
            tracing::error!("the library's thread panicked");
        }
    }
}

/// Readies a connection just opened: WAL for a file, the migrations with
/// the foreign keys off, then the foreign keys on.
fn prepare(mut connection: Connection) -> Result<Connection, LibraryError> {
    // The bundled SQLite turns the foreign keys on by default. A migration
    // that rebuilds a table (SQLite's twelve steps) must run with them off,
    // or dropping the old table would cascade to the rows that refer to
    // it; the pragma does nothing inside a transaction, and all the pending
    // migrations run in a single one, so it is set here.
    connection.pragma_update(None, "foreign_keys", false)?;
    // A commit appends to the log, with fewer syncs than a rollback journal
    // needs. A database in memory answers "memory".
    let mode: String =
        connection.pragma_update_and_check(None, "journal_mode", "wal", |row| row.get(0))?;
    if mode != "wal" && mode != "memory" {
        tracing::warn!(mode, "the library's database could not use WAL");
    }
    schema::migrations()
        .to_latest(&mut connection)
        .map_err(migration_error)?;
    connection.pragma_update(None, "foreign_keys", true)?;
    Ok(connection)
}

/// Answers the calls until every [`Library`] is dropped, then closes the
/// connection.
fn serve(mut connection: Connection, mut queue: mpsc::Receiver<Job>) {
    while let Some(job) = queue.blocking_recv() {
        // A call that panics answers nobody (its caller gets `Closed`); the
        // thread goes on with the next one.
        if panic::catch_unwind(AssertUnwindSafe(|| job(&mut connection))).is_err() {
            tracing::error!("a call to the library panicked");
            roll_back(&connection);
        }
    }
    if let Err((_, error)) = connection.close() {
        let error = LibraryError::from(error);
        tracing::warn!(%error, "the library's database did not close cleanly");
    }
    tracing::debug!("the library's thread ended");
}

/// Rolls back the transaction a call left open, and says whether there was
/// one: begun by hand (`BEGIN`), with no guard to end it.
///
/// Left open, it would take in every later write, each answered as done,
/// and lose them all when the connection closes.
fn roll_back(connection: &Connection) -> bool {
    if connection.is_autocommit() {
        return false;
    }
    tracing::error!("a call to the library left a transaction open");
    if let Err(error) = connection.execute_batch("ROLLBACK") {
        let error = LibraryError::from(error);
        tracing::error!(%error, "the call's transaction could not be rolled back");
    }
    true
}

/// The error of a migration: SQLite's own failure keeps its code (a full
/// disk, a read-only file); any other is [`LibraryError::Migration`].
fn migration_error(error: rusqlite_migration::Error) -> LibraryError {
    let error = match error {
        rusqlite_migration::Error::RusqliteError { err, .. } => match LibraryError::from(err) {
            sqlite @ LibraryError::Sqlite { .. } => sqlite,
            _ => LibraryError::Migration,
        },
        _ => LibraryError::Migration,
    };
    tracing::warn!(%error, "the library's database could not be brought to the latest schema");
    error
}

/// Keeps only the kind of a `rusqlite` error: its message can quote the
/// database's values, so it is dropped.
///
/// | `rusqlite`                                                  | `LibraryError`  |
/// | ----------------------------------------------------------- | --------------- |
/// | a UNIQUE or PRIMARY KEY constraint                          | `Duplicate`     |
/// | a FOREIGN KEY constraint: the row referred to is not there  | `NotFound`      |
/// | `QueryReturnedNoRows`                                       | `NotFound`      |
/// | reading a column (`FromSql`): wrong type, range or UTF-8    | `InvalidData`   |
/// | any other constraint (CHECK, NOT NULL, a STRICT type)       | `Statement`     |
/// | SQL that does not parse or names what the schema lacks      | `Statement`     |
/// | parameters or columns the statement does not have           | `Statement`     |
/// | any other failure of SQLite (the disk, the file, a lock)    | `Sqlite`        |
///
/// `Sqlite` keeps SQLite's extended result code. `Statement` is a bug, and
/// is logged with its kind or code.
impl From<rusqlite::Error> for LibraryError {
    fn from(error: rusqlite::Error) -> Self {
        use rusqlite::Error as E;
        match error {
            E::SqliteFailure(failure, _) => from_code(failure.extended_code),
            E::QueryReturnedNoRows => Self::NotFound,
            E::InvalidColumnType(..)
            | E::IntegralValueOutOfRange(..)
            | E::FromSqlConversionFailure(..)
            | E::Utf8Error(..) => Self::InvalidData,
            E::InvalidPath(_) => Self::Sqlite {
                code: ffi::SQLITE_CANTOPEN,
            },
            E::SqlInputError { .. } | E::MultipleStatement | E::Empty | E::NulError(_) => {
                statement("SQL")
            }
            E::InvalidParameterCount(..)
            | E::InvalidParameterName(_)
            | E::ToSqlConversionFailure(_) => statement("parameters"),
            E::InvalidColumnIndex(_) | E::InvalidColumnName(_) => statement("columns"),
            E::ExecuteReturnedResults
            | E::QueryReturnedMoreThanOneRow
            | E::StatementChangedRows(_)
            | E::InvalidQuery => statement("rows"),
            _ => statement("other"),
        }
    }
}

/// The error of SQLite's extended result code `code`.
fn from_code(code: i32) -> LibraryError {
    match code {
        ffi::SQLITE_CONSTRAINT_UNIQUE | ffi::SQLITE_CONSTRAINT_PRIMARYKEY => {
            LibraryError::Duplicate
        }
        // Every foreign key of the schema deletes or clears what refers to
        // a deleted row, so only a write that refers to a missing row fails.
        ffi::SQLITE_CONSTRAINT_FOREIGNKEY => LibraryError::NotFound,
        // The primary result code is the low byte of the extended one.
        _ => match code & 0xff {
            ffi::SQLITE_CONSTRAINT
            | ffi::SQLITE_ERROR
            | ffi::SQLITE_MISMATCH
            | ffi::SQLITE_MISUSE
            | ffi::SQLITE_RANGE => {
                tracing::warn!(code, "a statement of the library is wrong");
                LibraryError::Statement
            }
            _ => LibraryError::Sqlite { code },
        },
    }
}

/// A [`LibraryError::Statement`], logged with what `rusqlite` found wrong.
fn statement(kind: &'static str) -> LibraryError {
    tracing::warn!(kind, "a statement of the library is wrong");
    LibraryError::Statement
}

#[cfg(test)]
mod tests {
    use std::error::Error;
    use std::future::{poll_fn, Future};
    use std::path::PathBuf;
    use std::pin::pin;
    use std::task::Poll;
    use std::time::Duration;

    use rusqlite::types::FromSql;
    use rusqlite::{ffi, Connection};
    use tempfile::TempDir;

    use super::*;
    use crate::library::schema;
    use crate::library::types::Origin;

    type TestResult = Result<(), Box<dyn Error>>;

    /// A temporary folder, and the path of a database in it that does not
    /// exist yet.
    fn database() -> Result<(TempDir, PathBuf), std::io::Error> {
        let folder = tempfile::tempdir()?;
        let path = folder.path().join("library.sqlite");
        Ok((folder, path))
    }

    /// The schema version of a database at the latest migration: the number
    /// of migrations.
    fn latest_version() -> Result<i64, Box<dyn Error>> {
        let empty = Connection::open_in_memory()?;
        Ok(i64::from(schema::migrations().pending_migrations(&empty)?))
    }

    /// A database's schema: the type, name and SQL of every table, index,
    /// view and trigger.
    type Schema = Vec<(String, String, Option<String>)>;

    /// The schema the migrations give a database of their own.
    fn reference_schema() -> Result<Schema, Box<dyn Error>> {
        let mut connection = Connection::open_in_memory()?;
        connection.pragma_update(None, "foreign_keys", false)?;
        schema::migrations().to_latest(&mut connection)?;
        Ok(schema_of(&connection)?)
    }

    /// The schema of the database open on `connection`.
    fn schema_of(connection: &Connection) -> rusqlite::Result<Schema> {
        let mut statement =
            connection.prepare("SELECT type, name, sql FROM sqlite_schema ORDER BY type, name")?;
        let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
        rows.collect()
    }

    /// A pragma's value, read through the library.
    async fn pragma<T: FromSql + Send + 'static>(
        library: &Library,
        name: &'static str,
    ) -> Result<T, LibraryError> {
        library
            .call(
                move |connection| Ok(connection.pragma_query_value(None, name, |row| row.get(0))?),
            )
            .await
    }

    /// Stores a setting, the smallest write the schema has.
    async fn store(library: &Library, key: &'static str) -> Result<(), LibraryError> {
        library
            .call(move |connection| {
                connection.execute(
                    "INSERT INTO settings (key, value) VALUES (?1, 'value')",
                    [key],
                )?;
                Ok(())
            })
            .await
    }

    /// Whether the setting `key` is stored.
    async fn stored(library: &Library, key: &'static str) -> Result<bool, LibraryError> {
        library
            .call(move |connection| {
                Ok(connection.query_row(
                    "SELECT EXISTS (SELECT 1 FROM settings WHERE key = ?1)",
                    [key],
                    |row| row.get(0),
                )?)
            })
            .await
    }

    /// The error `statement` fails with, on a library in memory, through
    /// `From<rusqlite::Error>`.
    async fn failure<T, F>(statement: F) -> Result<LibraryError, Box<dyn Error>>
    where
        F: FnOnce(&mut Connection) -> rusqlite::Result<T> + Send + 'static,
        T: Send + 'static,
    {
        let library = Library::open_in_memory().await?;
        match library
            .call(move |connection| Ok(statement(connection)?))
            .await
        {
            Ok(_) => Err("the statement did not fail".into()),
            Err(error) => Ok(error),
        }
    }

    // --- Opening and the migrations ------------------------------------------

    #[tokio::test]
    async fn an_empty_database_is_brought_to_the_latest_migration() -> TestResult {
        let latest = latest_version()?;
        assert!(latest >= 1);
        let reference = reference_schema()?;

        // A file that does not exist yet, and one in memory.
        let (_folder, path) = database()?;
        for library in [
            Library::open(&path).await?,
            Library::open_in_memory().await?,
        ] {
            assert_eq!(pragma::<i64>(&library, "user_version").await?, latest);
            assert_eq!(
                library
                    .call(|connection| Ok(schema_of(connection)?))
                    .await?,
                reference
            );
        }

        // A file left at each earlier version, the empty one (0) first.
        for version in 0..latest {
            let (_folder, path) = database()?;
            let mut connection = Connection::open(&path)?;
            connection.pragma_update(None, "foreign_keys", false)?;
            schema::migrations().to_version(&mut connection, usize::try_from(version)?)?;
            connection.close().map_err(|(_, error)| error)?;

            let library = Library::open(&path).await?;
            assert_eq!(
                pragma::<i64>(&library, "user_version").await?,
                latest,
                "from {version}"
            );
            assert_eq!(
                library
                    .call(|connection| Ok(schema_of(connection)?))
                    .await?,
                reference,
                "from {version}"
            );
        }
        Ok(())
    }

    #[tokio::test]
    async fn opening_again_applies_nothing() -> TestResult {
        let (_folder, path) = database()?;
        let library = Library::open(&path).await?;
        store(&library, "kept").await?;
        // SQLite counts every change of the schema in this number.
        let schema_version: i64 = pragma(&library, "schema_version").await?;
        drop(library);

        let library = Library::open(&path).await?;
        assert_eq!(
            pragma::<i64>(&library, "schema_version").await?,
            schema_version
        );
        assert_eq!(
            pragma::<i64>(&library, "user_version").await?,
            latest_version()?
        );
        assert!(stored(&library, "kept").await?);
        Ok(())
    }

    #[tokio::test]
    async fn a_database_newer_than_lectern_is_refused() -> TestResult {
        let (_folder, path) = database()?;
        let connection = Connection::open(&path)?;
        connection.pragma_update(None, "user_version", latest_version()? + 1)?;
        connection.close().map_err(|(_, error)| error)?;

        assert_eq!(
            Library::open(&path).await.err(),
            Some(LibraryError::Migration)
        );
        Ok(())
    }

    #[tokio::test]
    async fn a_migration_that_fails_says_whether_sqlite_failed() -> TestResult {
        // No room for the tables, as on a full disk: SQLite's own failure.
        let full = Library::start(|| {
            let connection = Connection::open_in_memory()?;
            connection.pragma_update_and_check(None, "max_page_count", 2, |_| Ok(()))?;
            Ok(connection)
        })
        .await;
        assert_eq!(
            full.err(),
            Some(LibraryError::Sqlite {
                code: ffi::SQLITE_FULL
            })
        );

        // A database of something else, with a table of the same name: the
        // migration does not fit it.
        let foreign = Library::start(|| {
            let connection = Connection::open_in_memory()?;
            connection.execute_batch("CREATE TABLE items (name TEXT)")?;
            Ok(connection)
        })
        .await;
        assert_eq!(foreign.err(), Some(LibraryError::Migration));
        Ok(())
    }

    #[tokio::test]
    async fn the_file_is_in_wal_mode_with_the_foreign_keys_on() -> TestResult {
        let (_folder, path) = database()?;
        let file = Library::open(&path).await?;
        assert_eq!(pragma::<String>(&file, "journal_mode").await?, "wal");
        assert!(pragma::<bool>(&file, "foreign_keys").await?);

        let memory = Library::open_in_memory().await?;
        assert!(pragma::<bool>(&memory, "foreign_keys").await?);
        Ok(())
    }

    #[tokio::test]
    async fn giving_up_on_an_open_does_not_wait_for_the_thread() -> TestResult {
        let (started, has_started) = tokio::sync::oneshot::channel();
        let (release, released) = std::sync::mpsc::channel::<()>();
        let (report, reported) = std::sync::mpsc::channel();
        {
            // An opening held up, as one that waits for a lock on the file.
            let mut open = pin!(Library::start(move || {
                let _ = started.send(());
                let _ = report.send(released.recv_timeout(Duration::from_secs(10)).is_ok());
                Connection::open_in_memory()
            }));
            let polled = poll_fn(|context| Poll::Ready(open.as_mut().poll(context))).await;
            assert!(polled.is_pending());
            has_started.await?;
        }
        // The future is dropped, and the thread is still held up. Had the
        // drop waited for it, this would come only after the thread gave up.
        let _ = release.send(());
        assert!(reported.recv()?, "the drop waited for the thread");
        Ok(())
    }

    // --- The thread -------------------------------------------------------------

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn many_calls_at_once_all_arrive() -> TestResult {
        // More than the queue holds, so that some calls wait for room.
        const CALLS: i64 = 500;
        let library = Library::open_in_memory().await?;
        let mut calls = tokio::task::JoinSet::new();
        for n in 0..CALLS {
            let library = library.clone();
            calls.spawn(async move {
                library
                    .call(move |connection| {
                        connection.execute(
                            "INSERT INTO settings (key, value) VALUES (?1, ?2)",
                            [format!("key {n}"), n.to_string()],
                        )?;
                        Ok(n)
                    })
                    .await
            });
        }
        let mut answers = Vec::new();
        while let Some(answer) = calls.join_next().await {
            answers.push(answer??);
        }
        answers.sort_unstable();
        assert!(answers.iter().copied().eq(0..CALLS));

        let count: i64 = library
            .call(|connection| {
                Ok(connection.query_row("SELECT count(*) FROM settings", [], |row| row.get(0))?)
            })
            .await?;
        assert_eq!(count, CALLS);
        Ok(())
    }

    #[tokio::test]
    async fn a_call_returns_the_closures_error() -> TestResult {
        let library = Library::open_in_memory().await?;
        let answer: Result<(), _> = library.call(|_| Err(LibraryError::NotFound)).await;
        assert_eq!(answer, Err(LibraryError::NotFound));
        Ok(())
    }

    #[tokio::test]
    async fn dropping_the_last_clone_closes_the_database() -> TestResult {
        let (folder, path) = database()?;
        let wal = folder.path().join("library.sqlite-wal");
        let library = Library::open(&path).await?;
        let clone = library.clone();
        store(&library, "written").await?;
        assert!(wal.exists());

        // A clone still reaches the same thread.
        drop(library);
        assert!(stored(&clone, "written").await?);

        // The last drop waits for the thread, which closes the connection:
        // SQLite then moves the WAL into the file and deletes it.
        drop(clone);
        assert!(!wal.exists());
        let connection = Connection::open(&path)?;
        let written: bool = connection.query_row(
            "SELECT EXISTS (SELECT 1 FROM settings WHERE key = 'written')",
            [],
            |row| row.get(0),
        )?;
        assert!(written);
        Ok(())
    }

    #[tokio::test]
    async fn the_end_comes_when_the_last_clone_is_gone_and_not_before() -> TestResult {
        let library = Library::open_in_memory().await?;
        let clone = library.clone();
        let ended = library.ended();
        drop(library);
        let early = tokio::time::timeout(Duration::from_millis(50), ended.clone().wait()).await;
        assert!(early.is_err(), "a clone is still there");
        // The thread joins in the drop of the last clone: the end is told.
        drop(clone);
        tokio::time::timeout(Duration::from_secs(5), ended.wait()).await?;
        Ok(())
    }

    #[tokio::test]
    async fn a_call_may_drop_the_last_clone() -> TestResult {
        let (folder, path) = database()?;
        let wal = folder.path().join("library.sqlite-wal");
        let library = Library::open(&path).await?;
        store(&library, "before").await?;
        assert!(wal.exists());

        let last = library.clone();
        let (started, has_started) = tokio::sync::oneshot::channel();
        let (release, released) = std::sync::mpsc::channel::<()>();
        {
            let mut call = pin!(library.call(move |connection| {
                if started.send(()).is_err() {
                    return Err(LibraryError::Closed);
                }
                released.recv().map_err(|_| LibraryError::Closed)?;
                // The last clone, dropped on the database's own thread.
                drop(last);
                // Reached only if that drop went well.
                connection.execute("INSERT INTO settings (key, value) VALUES ('after', '')", [])?;
                Ok(())
            }));
            // Polled once, the call is queued; then nobody waits for it.
            let polled = poll_fn(|context| Poll::Ready(call.as_mut().poll(context))).await;
            assert!(polled.is_pending());
            has_started.await?;
        }
        drop(library);
        release.send(())?;

        // The thread ends by itself, and closes the database.
        for _ in 0..500 {
            if !wal.exists() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(!wal.exists());
        let connection = Connection::open(&path)?;
        let after: bool = connection.query_row(
            "SELECT EXISTS (SELECT 1 FROM settings WHERE key = 'after')",
            [],
            |row| row.get(0),
        )?;
        assert!(after);
        Ok(())
    }

    #[tokio::test]
    async fn a_call_that_panics_answers_closed_and_the_library_goes_on() -> TestResult {
        let library = Library::open_in_memory().await?;
        let answer = library
            .call(|connection| -> Result<(), LibraryError> {
                connection.execute_batch(
                    "BEGIN; INSERT INTO settings (key, value) VALUES ('lost', '')",
                )?;
                panic!("a bug in a call");
            })
            .await;
        assert_eq!(answer, Err(LibraryError::Closed));

        // Its transaction was rolled back, and the next call is answered.
        assert!(!stored(&library, "lost").await?);
        assert!(
            library
                .call(|connection| Ok(connection.is_autocommit()))
                .await?
        );
        Ok(())
    }

    /// After a call that left a transaction open: its write is gone, the
    /// next call may open a transaction, and a later write is in the file
    /// after the library closes.
    async fn assert_later_writes_survive(library: Library, path: &Path) -> TestResult {
        assert!(!stored(&library, "left open").await?);
        library
            .call(|connection| Ok(connection.transaction()?.commit()?))
            .await?;
        store(&library, "later").await?;
        drop(library);

        let library = Library::open(path).await?;
        assert!(stored(&library, "later").await?);
        assert!(!stored(&library, "left open").await?);
        Ok(())
    }

    #[tokio::test]
    async fn a_failed_call_leaves_no_transaction_open() -> TestResult {
        let (_folder, path) = database()?;
        let library = Library::open(&path).await?;
        // The second insert fails, so the batch never reaches its COMMIT.
        let answer = library
            .call(|connection| {
                Ok(connection.execute_batch(
                    "BEGIN;
                     INSERT INTO settings (key, value) VALUES ('left open', '');
                     INSERT INTO settings (key, value) VALUES ('left open', '');
                     COMMIT;",
                )?)
            })
            .await;
        // The call's own error is kept.
        assert_eq!(answer, Err(LibraryError::Duplicate));
        assert_later_writes_survive(library, &path).await
    }

    #[tokio::test]
    async fn a_call_that_forgets_to_commit_is_a_statement_error() -> TestResult {
        let (_folder, path) = database()?;
        let library = Library::open(&path).await?;
        let answer = library
            .call(|connection| {
                Ok(connection.execute_batch(
                    "BEGIN; INSERT INTO settings (key, value) VALUES ('left open', '');",
                )?)
            })
            .await;
        // Its write is rolled back, so it must not answer that all went well.
        assert_eq!(answer, Err(LibraryError::Statement));
        assert_later_writes_survive(library, &path).await
    }

    // --- From<rusqlite::Error> --------------------------------------------------

    #[tokio::test]
    async fn a_value_already_taken_is_a_duplicate() -> TestResult {
        // UNIQUE: a tag's name, whatever the case of its ASCII letters.
        let error = failure(|connection| {
            connection.execute("INSERT INTO tags (name) VALUES ('Receitas')", [])?;
            connection.execute("INSERT INTO tags (name) VALUES ('receitas')", [])
        })
        .await?;
        assert_eq!(error, LibraryError::Duplicate);

        // PRIMARY KEY: a setting's key.
        let error = failure(|connection| {
            connection.execute("INSERT INTO settings (key, value) VALUES ('k', 'a')", [])?;
            connection.execute("INSERT INTO settings (key, value) VALUES ('k', 'b')", [])
        })
        .await?;
        assert_eq!(error, LibraryError::Duplicate);
        Ok(())
    }

    #[tokio::test]
    async fn no_row_is_not_found() -> TestResult {
        let error = failure(|connection| {
            connection.query_row("SELECT title FROM folders WHERE id = 1", [], |row| {
                row.get::<_, String>(0)
            })
        })
        .await?;
        assert_eq!(error, LibraryError::NotFound);
        Ok(())
    }

    #[tokio::test]
    async fn a_reference_to_a_missing_row_is_not_found() -> TestResult {
        // No item 1 and no tag 1: the foreign keys are on.
        let error = failure(|connection| {
            connection.execute("INSERT INTO item_tags (item_id, tag_id) VALUES (1, 1)", [])
        })
        .await?;
        assert_eq!(error, LibraryError::NotFound);
        Ok(())
    }

    #[tokio::test]
    async fn a_value_that_cannot_be_read_is_invalid_data() -> TestResult {
        // An unknown code.
        let error = failure(|connection| {
            connection.query_row("SELECT 'web'", [], |row| row.get::<_, Origin>(0))
        })
        .await?;
        assert_eq!(error, LibraryError::InvalidData);
        // Out of the type's range.
        let error =
            failure(|connection| connection.query_row("SELECT 300", [], |row| row.get::<_, u8>(0)))
                .await?;
        assert_eq!(error, LibraryError::InvalidData);
        // Text that is not UTF-8.
        let error = failure(|connection| {
            connection.query_row("SELECT CAST(x'ff' AS TEXT)", [], |row| {
                row.get::<_, String>(0)
            })
        })
        .await?;
        assert_eq!(error, LibraryError::InvalidData);
        // NULL where a value is due.
        let error = failure(|connection| {
            connection.query_row("SELECT NULL", [], |row| row.get::<_, i64>(0))
        })
        .await?;
        assert_eq!(error, LibraryError::InvalidData);
        Ok(())
    }

    #[tokio::test]
    async fn a_statement_that_does_not_fit_is_a_statement_error() -> TestResult {
        for sql in [
            // It does not parse.
            "SELEC 1",
            // It names what the schema lacks.
            "SELECT * FROM shelves",
            "SELECT shelf FROM items",
            // NOT NULL: a content row must name its plain text.
            "INSERT INTO items (id, origin, residence, saved_at) VALUES (1, 'url', 'local', 0);
             INSERT INTO content (item_id, state, source, fetched_at)
             VALUES (1, 'unavailable', 'local', 0)",
            // CHECK: an unknown code.
            "INSERT INTO items (origin, residence, saved_at) VALUES ('web', 'local', 0)",
            // STRICT: text in an INTEGER column.
            "INSERT INTO items (origin, residence, saved_at) VALUES ('url', 'local', 'today')",
        ] {
            let error = failure(move |connection| connection.execute_batch(sql)).await?;
            assert_eq!(error, LibraryError::Statement, "{sql}");
        }

        // Fewer parameters than the statement has.
        let error = failure(|connection| {
            connection.execute("INSERT INTO settings (key, value) VALUES (?1, ?2)", ["key"])
        })
        .await?;
        assert_eq!(error, LibraryError::Statement);
        // A column the statement does not have.
        let error =
            failure(|connection| connection.query_row("SELECT 1", [], |row| row.get::<_, i64>(1)))
                .await?;
        assert_eq!(error, LibraryError::Statement);

        // FTS5's message quotes the query; the error keeps none of it.
        let error = failure(|connection| {
            connection.query_row(
                "SELECT rowid FROM items_fts WHERE items_fts MATCH ?1",
                ["\"açúcar"],
                |row| row.get::<_, i64>(0),
            )
        })
        .await?;
        assert_eq!(error, LibraryError::Statement);
        assert!(!format!("{error} {error:?}").contains("açúcar"));
        Ok(())
    }

    #[tokio::test]
    async fn a_failure_of_sqlite_keeps_its_code() -> TestResult {
        // A write on a connection that may only read.
        let error = failure(|connection| {
            connection.pragma_update(None, "query_only", true)?;
            connection.execute("INSERT INTO settings (key, value) VALUES ('k', 'v')", [])
        })
        .await?;
        assert_eq!(
            error,
            LibraryError::Sqlite {
                code: ffi::SQLITE_READONLY
            }
        );

        // A file that is not a database.
        let (folder, path) = database()?;
        std::fs::write(&path, "Not a database. ".repeat(64))?;
        assert_eq!(
            Library::open(&path).await.err(),
            Some(LibraryError::Sqlite {
                code: ffi::SQLITE_NOTADB
            })
        );

        // A folder that does not exist.
        let path = folder.path().join("missing").join("library.sqlite");
        assert!(matches!(
            Library::open(&path).await.err(),
            Some(LibraryError::Sqlite { code }) if code & 0xff == ffi::SQLITE_CANTOPEN
        ));
        Ok(())
    }

    #[tokio::test]
    async fn the_code_of_a_failure_is_the_extended_one() -> TestResult {
        let (_folder, path) = database()?;
        let library = Library::open(&path).await?;
        let answer = library
            .call(move |connection| {
                let transaction = connection.transaction()?;
                transaction.query_row("SELECT count(*) FROM settings", [], |_| Ok(()))?;
                // Another connection writes after the transaction read, so
                // the transaction may no longer write.
                Connection::open(&path)?
                    .execute("INSERT INTO settings (key, value) VALUES ('other', '')", [])?;
                transaction.execute("INSERT INTO settings (key, value) VALUES ('own', '')", [])?;
                Ok(transaction.commit()?)
            })
            .await;
        // 517, not its primary code, SQLITE_BUSY (5).
        assert_eq!(
            answer,
            Err(LibraryError::Sqlite {
                code: ffi::SQLITE_BUSY_SNAPSHOT
            })
        );
        Ok(())
    }
}
