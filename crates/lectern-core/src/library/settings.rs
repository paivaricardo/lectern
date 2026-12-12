// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The settings of the app, by typed key, with their defaults; never a
//! secret: those live in the keyring (`secrets/`). Written by TAR-053.
//!
//! Each setting is a constant [`Setting`], read and written on the
//! connection inside a call to the library:
//!
//! ```
//! use std::time::Duration;
//!
//! use lectern_core::library::connection::Library;
//! use lectern_core::library::settings::SYNC_INTERVAL;
//! use lectern_core::library::LibraryError;
//!
//! async fn time_between_syncs(library: &Library) -> Result<Option<Duration>, LibraryError> {
//!     let interval = library
//!         .call(|connection| SYNC_INTERVAL.read(connection))
//!         .await?;
//!     Ok(interval.duration())
//! }
//! ```
//!
//! Neither [`Setting::read`] nor [`Setting::write`] begins a transaction: on
//! a `Transaction`, which derefs to its connection, a write stands or falls
//! with the changes to the other tables.
//!
//! A new setting is a new constant here; a type of its own only derives
//! `Serialize` and `Deserialize`. The keys and the stored form of the values
//! are in the users' files, so they never change once they ship.

use std::time::Duration;

use rusqlite::types::ValueRef;
use rusqlite::{Connection, OptionalExtension};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::LibraryError;

/// Whether Para ler goes along with Instapaper: the switch "Sync To Read
/// with Instapaper". Off until an account connects, which turns it on
/// (TAR-056).
pub const INSTAPAPER_SYNC: Setting<bool> = Setting::new("instapaper.sync", || false);

/// The name of the Instapaper account last connected, only to show it. It can
/// change on Instapaper, and having one does not mean that an account is
/// connected; which account it was is in `sync_state.account_id`.
pub const INSTAPAPER_USERNAME: Setting<Option<String>> =
    Setting::new("instapaper.username", || None);

/// Whether an Instapaper account is connected, as far as Lectern knows, and
/// whether the token of one that is not may still be in the keyring. Only
/// `sync/account.rs` writes it (TAR-056).
pub const INSTAPAPER_LINK: Setting<InstapaperLink> =
    Setting::new("instapaper.link", || InstapaperLink::Disconnected);

/// How often the periodic sync runs: "Check for New Items".
pub const SYNC_INTERVAL: Setting<SyncInterval> =
    Setting::new("sync.interval", || SyncInterval::HalfHour);

/// A setting of the app: its key in the `settings` table, the type of its
/// value and its default.
#[derive(Debug)]
pub struct Setting<T> {
    key: &'static str,
    default: fn() -> T,
}

impl<T> Setting<T> {
    /// Private: every key is declared in this file, side by side, so that no
    /// two are equal.
    const fn new(key: &'static str, default: fn() -> T) -> Self {
        Self { key, default }
    }
}

impl<T: Serialize + DeserializeOwned> Setting<T> {
    /// The stored value, or the default when there is none.
    ///
    /// A stored value that cannot be read as a `T` (a newer Lectern wrote
    /// it, or it is damaged) also gives the default, so that one preference
    /// never keeps the app from opening. It stays as it is until the next
    /// [`write`](Self::write), and the log names its key alone. A failure of
    /// the database itself is an error.
    pub fn read(&self, connection: &Connection) -> Result<T, LibraryError> {
        let stored = connection
            .query_row(
                "SELECT value FROM settings WHERE key = ?1",
                [self.key],
                |row| Ok(self.decode(row.get_ref(0)?)),
            )
            .optional()?;
        Ok(stored.unwrap_or_else(self.default))
    }

    /// Stores `value`, in place of the one before. Every later
    /// [`read`](Self::read) gives it back.
    pub fn write(&self, connection: &Connection, value: &T) -> Result<(), LibraryError> {
        let text = serde_json::to_string(value)
            .map_err(|error| rusqlite::Error::ToSqlConversionFailure(error.into()))?;
        connection.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            [self.key, &text],
        )?;
        Ok(())
    }

    /// The value of a stored text, in JSON, or the default when it cannot be
    /// read. The errors are dropped here: they can quote the text.
    fn decode(&self, stored: ValueRef<'_>) -> T {
        let value = stored
            .as_str()
            .ok()
            .and_then(|text| serde_json::from_str(text).ok());
        value.unwrap_or_else(|| {
            tracing::warn!(
                key = self.key,
                "a stored setting could not be read: its default is used"
            );
            (self.default)()
        })
    }
}

/// The link to the Instapaper account.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstapaperLink {
    /// No account is connected, and Lectern knows of no token left in the
    /// keyring. There may be one all the same, as this is also the default of
    /// a value that cannot be read: a new connection writes over it.
    Disconnected,
    Connected,
    /// Disconnected, with the token still in the keyring, so that Undo brings
    /// the account back with the switch where it was.
    Undoable {
        sync: bool,
    },
    /// No account is connected, and the keyring may hold a token that nobody
    /// will use: it is to be deleted.
    Leftover,
}

/// How often the periodic sync runs, one of the choices of "Check for New
/// Items".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SyncInterval {
    #[serde(rename = "15m")]
    QuarterHour,
    #[serde(rename = "30m")]
    HalfHour,
    #[serde(rename = "1h")]
    Hour,
    #[serde(rename = "3h")]
    ThreeHours,
    #[serde(rename = "1d")]
    Day,
    /// Only when the user asks.
    #[serde(rename = "manual")]
    Manual,
}

impl SyncInterval {
    /// The time from one sync to the next; `None` when only the user starts
    /// one.
    pub const fn duration(self) -> Option<Duration> {
        match self {
            Self::QuarterHour => Some(Duration::from_mins(15)),
            Self::HalfHour => Some(Duration::from_mins(30)),
            Self::Hour => Some(Duration::from_hours(1)),
            Self::ThreeHours => Some(Duration::from_hours(3)),
            Self::Day => Some(Duration::from_hours(24)),
            Self::Manual => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::error::Error;
    use std::fmt::{Debug, Write};
    use std::sync::{Arc, Mutex};

    use tracing::field::Field;
    use tracing::{span, subscriber, Event, Metadata, Subscriber};

    use super::*;
    use crate::library::connection::Library;

    type TestResult = Result<(), Box<dyn Error>>;

    /// The value of every setting.
    type Values = (bool, Option<String>, InstapaperLink, SyncInterval);

    /// The defaults.
    const DEFAULTS: Values = (
        false,
        None,
        InstapaperLink::Disconnected,
        SyncInterval::HalfHour,
    );

    /// Reads every setting.
    fn read_all(connection: &Connection) -> Result<Values, LibraryError> {
        Ok((
            INSTAPAPER_SYNC.read(connection)?,
            INSTAPAPER_USERNAME.read(connection)?,
            INSTAPAPER_LINK.read(connection)?,
            SYNC_INTERVAL.read(connection)?,
        ))
    }

    /// The rows of the table, in the order of the keys, each value in bytes:
    /// a damaged one may not be UTF-8.
    fn rows(connection: &Connection) -> Result<Vec<(String, Vec<u8>)>, LibraryError> {
        let mut statement =
            connection.prepare("SELECT key, CAST(value AS BLOB) FROM settings ORDER BY key")?;
        let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Stores `text` under `key` as it is, without the typed key.
    fn store(connection: &Connection, key: &str, text: &[u8]) -> Result<(), LibraryError> {
        connection.execute(
            "INSERT INTO settings (key, value) VALUES (?1, CAST(?2 AS TEXT))",
            (key, text),
        )?;
        Ok(())
    }

    /// Writes down the fields of every event, and nothing else of it.
    struct Log(Arc<Mutex<String>>);

    impl Subscriber for Log {
        fn enabled(&self, _: &Metadata<'_>) -> bool {
            true
        }

        fn new_span(&self, _: &span::Attributes<'_>) -> span::Id {
            span::Id::from_u64(1)
        }

        fn record(&self, _: &span::Id, _: &span::Record<'_>) {}

        fn record_follows_from(&self, _: &span::Id, _: &span::Id) {}

        fn event(&self, event: &Event<'_>) {
            let mut log = self.0.lock().unwrap();
            event.record(&mut |field: &Field, value: &dyn Debug| {
                writeln!(log, "{field}: {value:?}").unwrap();
            });
        }

        fn enter(&self, _: &span::Id) {}

        fn exit(&self, _: &span::Id) {}
    }

    /// Runs `f` and returns its answer with all it logged.
    fn logged<T>(f: impl FnOnce() -> T) -> (T, String) {
        let log = Arc::new(Mutex::new(String::new()));
        let answer = subscriber::with_default(Log(Arc::clone(&log)), f);
        let log = log.lock().unwrap().clone();
        (answer, log)
    }

    #[tokio::test]
    async fn with_nothing_stored_each_setting_has_its_default() -> TestResult {
        let library = Library::open_in_memory().await?;
        let values = library.call(|connection| read_all(connection)).await?;
        assert_eq!(values, DEFAULTS);
        Ok(())
    }

    #[tokio::test]
    async fn each_setting_keeps_its_last_value_and_no_other() -> TestResult {
        let library = Library::open_in_memory().await?;
        let name = Some("ana@example.org".to_owned());
        let disconnected = InstapaperLink::Disconnected;
        let undoable = InstapaperLink::Undoable { sync: true };
        let read = library
            .call({
                let name = name.clone();
                move |connection| {
                    let mut read = Vec::new();
                    INSTAPAPER_USERNAME.write(connection, &name)?;
                    read.push(read_all(connection)?);
                    SYNC_INTERVAL.write(connection, &SyncInterval::Day)?;
                    read.push(read_all(connection)?);
                    INSTAPAPER_SYNC.write(connection, &true)?;
                    read.push(read_all(connection)?);
                    INSTAPAPER_LINK.write(connection, &undoable)?;
                    read.push(read_all(connection)?);
                    SYNC_INTERVAL.write(connection, &SyncInterval::Manual)?;
                    read.push(read_all(connection)?);
                    INSTAPAPER_USERNAME.write(connection, &None)?;
                    read.push(read_all(connection)?);
                    INSTAPAPER_SYNC.write(connection, &false)?;
                    read.push(read_all(connection)?);
                    INSTAPAPER_LINK.write(connection, &InstapaperLink::Connected)?;
                    read.push(read_all(connection)?);
                    Ok(read)
                }
            })
            .await?;
        assert_eq!(
            read,
            [
                (false, name.clone(), disconnected, SyncInterval::HalfHour),
                (false, name.clone(), disconnected, SyncInterval::Day),
                (true, name.clone(), disconnected, SyncInterval::Day),
                (true, name.clone(), undoable, SyncInterval::Day),
                (true, name, undoable, SyncInterval::Manual),
                (true, None, undoable, SyncInterval::Manual),
                (false, None, undoable, SyncInterval::Manual),
                (false, None, InstapaperLink::Connected, SyncInterval::Manual),
            ]
        );
        Ok(())
    }

    /// The keys and the text are in the users' files: they never change.
    #[tokio::test]
    async fn the_stored_form_is_fixed() -> TestResult {
        let library = Library::open_in_memory().await?;
        let stored = library
            .call(|connection| {
                INSTAPAPER_SYNC.write(connection, &true)?;
                INSTAPAPER_USERNAME.write(connection, &Some("ana \"a\"".to_owned()))?;
                INSTAPAPER_LINK.write(connection, &InstapaperLink::Connected)?;
                SYNC_INTERVAL.write(connection, &SyncInterval::HalfHour)?;
                rows(connection)
            })
            .await?;
        assert_eq!(
            stored,
            [
                ("instapaper.link".to_owned(), br#""connected""#.to_vec()),
                ("instapaper.sync".to_owned(), b"true".to_vec()),
                ("instapaper.username".to_owned(), br#""ana \"a\"""#.to_vec()),
                ("sync.interval".to_owned(), br#""30m""#.to_vec()),
            ]
        );
        Ok(())
    }

    #[tokio::test]
    async fn each_link_has_its_stored_form() -> TestResult {
        let cases = [
            (InstapaperLink::Disconnected, r#""disconnected""#),
            (InstapaperLink::Connected, r#""connected""#),
            (
                InstapaperLink::Undoable { sync: true },
                r#"{"undoable":{"sync":true}}"#,
            ),
            (
                InstapaperLink::Undoable { sync: false },
                r#"{"undoable":{"sync":false}}"#,
            ),
            (InstapaperLink::Leftover, r#""leftover""#),
        ];
        let library = Library::open_in_memory().await?;
        for (link, text) in cases {
            let (stored, read) = library
                .call(move |connection| {
                    INSTAPAPER_LINK.write(connection, &link)?;
                    Ok((rows(connection)?, INSTAPAPER_LINK.read(connection)?))
                })
                .await?;
            let row = ("instapaper.link".to_owned(), text.as_bytes().to_vec());
            assert_eq!(stored, [row]);
            assert_eq!(read, link);
        }
        Ok(())
    }

    #[tokio::test]
    async fn each_interval_has_its_code_and_its_time() -> TestResult {
        const MINUTE: u64 = 60;
        const HOUR: u64 = 60 * MINUTE;
        let cases = [
            (SyncInterval::QuarterHour, r#""15m""#, Some(15 * MINUTE)),
            (SyncInterval::HalfHour, r#""30m""#, Some(30 * MINUTE)),
            (SyncInterval::Hour, r#""1h""#, Some(HOUR)),
            (SyncInterval::ThreeHours, r#""3h""#, Some(3 * HOUR)),
            (SyncInterval::Day, r#""1d""#, Some(24 * HOUR)),
            (SyncInterval::Manual, r#""manual""#, None),
        ];
        let library = Library::open_in_memory().await?;
        for (interval, code, seconds) in cases {
            let (stored, read) = library
                .call(move |connection| {
                    SYNC_INTERVAL.write(connection, &interval)?;
                    Ok((rows(connection)?, SYNC_INTERVAL.read(connection)?))
                })
                .await?;
            let row = ("sync.interval".to_owned(), code.as_bytes().to_vec());
            assert_eq!(stored, [row]);
            assert_eq!(read, interval);
            assert_eq!(interval.duration(), seconds.map(Duration::from_secs));
        }
        Ok(())
    }

    /// Connecting an account (TAR-056) writes the settings and other tables
    /// together.
    #[tokio::test]
    async fn a_write_belongs_to_the_callers_transaction() -> TestResult {
        let library = Library::open_in_memory().await?;
        for commit in [false, true] {
            let (inside, after, accounts) = library
                .call(move |connection| {
                    let transaction = connection.transaction()?;
                    transaction.execute(
                        "INSERT INTO sync_state (service, account_id) VALUES ('instapaper', 42)",
                        [],
                    )?;
                    INSTAPAPER_SYNC.write(&transaction, &true)?;
                    let inside = INSTAPAPER_SYNC.read(&transaction)?;
                    if commit {
                        transaction.commit()?;
                    } else {
                        drop(transaction);
                    }
                    let accounts: i64 =
                        connection
                            .query_row("SELECT count(*) FROM sync_state", [], |row| row.get(0))?;
                    Ok((inside, INSTAPAPER_SYNC.read(connection)?, accounts))
                })
                .await?;
            assert!(inside, "commit: {commit}");
            assert_eq!(after, commit);
            assert_eq!(accounts, i64::from(commit));
        }
        Ok(())
    }

    /// Every test that reads such a value does it inside [`logged`]: an
    /// event first met by a thread with no subscriber may be left out of a
    /// log that another thread is keeping.
    #[tokio::test]
    async fn an_unreadable_value_gives_the_default_and_is_kept_but_never_logged() -> TestResult {
        let cases: [(&str, &[u8]); 12] = [
            // A newer Lectern's.
            ("sync.interval", br#""fortnight""#),
            ("sync.interval", br#"{"minutes":45}"#),
            ("instapaper.sync", br#""articles only""#),
            ("instapaper.link", br#""paused""#),
            ("instapaper.link", br#"{"undoable":{}}"#),
            // Damaged.
            ("sync.interval", b"30m"),
            ("sync.interval", b""),
            ("instapaper.sync", b"1"),
            ("instapaper.sync", b"true\0"),
            ("instapaper.username", b"ana@example.org"),
            ("instapaper.username", br#""ana@example.org"#),
            ("instapaper.username", b"\"ana\xff@example.org\""),
        ];
        for (key, text) in cases {
            let library = Library::open_in_memory().await?;
            let ((values, stored), log) = library
                .call(move |connection| {
                    store(connection, key, text)?;
                    let (values, log) = logged(|| read_all(connection));
                    Ok(((values?, rows(connection)?), log))
                })
                .await?;
            let case = format!("{key}: {}", text.escape_ascii());
            assert_eq!(values, DEFAULTS, "{case}");
            assert_eq!(stored, [(key.to_owned(), text.to_vec())], "{case}");
            assert_eq!(
                log,
                format!(
                    "message: a stored setting could not be read: its default is used\n\
                     key: {key:?}\n"
                ),
                "{case}"
            );
        }
        Ok(())
    }

    #[tokio::test]
    async fn a_write_replaces_an_unreadable_value() -> TestResult {
        let library = Library::open_in_memory().await?;
        let interval = library
            .call(|connection| {
                store(connection, "sync.interval", b"\xff")?;
                SYNC_INTERVAL.write(connection, &SyncInterval::Hour)?;
                SYNC_INTERVAL.read(connection)
            })
            .await?;
        assert_eq!(interval, SyncInterval::Hour);
        Ok(())
    }

    #[tokio::test]
    async fn a_failure_of_the_database_is_an_error_not_a_default() -> TestResult {
        let library = Library::open_in_memory().await?;
        let ((read, written), log) = library
            .call(|connection| {
                connection.execute("DROP TABLE settings", [])?;
                let name = Some("ana@example.org".to_owned());
                Ok(logged(|| {
                    (
                        INSTAPAPER_USERNAME.read(connection),
                        INSTAPAPER_USERNAME.write(connection, &name),
                    )
                }))
            })
            .await?;
        assert_eq!(read, Err(LibraryError::Statement));
        assert_eq!(written, Err(LibraryError::Statement));
        assert!(!log.contains("ana@example.org"), "{log}");
        Ok(())
    }

    #[tokio::test]
    async fn a_value_with_no_json_form_is_an_error_and_is_not_stored() -> TestResult {
        // The key of a JSON object is a string.
        const PAIRS: Setting<BTreeMap<(u8, u8), u8>> = Setting::new("pairs", BTreeMap::new);
        let library = Library::open_in_memory().await?;
        let (written, stored) = library
            .call(|connection| {
                let written = PAIRS.write(connection, &BTreeMap::from([((1, 2), 3)]));
                Ok((written, rows(connection)?))
            })
            .await?;
        assert_eq!(written, Err(LibraryError::Statement));
        assert_eq!(stored, []);
        Ok(())
    }
}
