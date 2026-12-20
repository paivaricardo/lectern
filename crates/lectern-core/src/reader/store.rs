// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The reading settings in SQLite, one key for each, through
//! [`Setting`](crate::library::settings::Setting). Written by TAR-093; the
//! keys and the types are in [`settings`](super::settings) (TAR-088).
//!
//! Each function takes the connection that a closure of
//! [`Library::call`](crate::library::connection::Library::call) has, or the
//! transaction of a command (a `&Transaction` is a `&Connection`), as the
//! settings of the library do: it begins no transaction, so a write stands or
//! falls with the caller's. The error is the library's, as `Core::read` and
//! `Core::command` ask of what they run.

use rusqlite::Connection;
use serde::de::DeserializeOwned;
use serde::Serialize;

use super::settings::{self, ReaderSettings};
use crate::library::settings::Setting;
use crate::library::LibraryError;

/// Every setting, each with its default when it is not stored or cannot be
/// read: a value out of its range, or damaged, is the default of that setting
/// and the log names its key (never the value). A failure of the database is an
/// error, never a default.
pub fn read(connection: &Connection) -> Result<ReaderSettings, LibraryError> {
    Ok(ReaderSettings {
        size: settings::SIZE.read(connection)?,
        line_height: settings::LINE_HEIGHT.read(connection)?,
        paragraph_spacing: settings::PARAGRAPH_SPACING.read(connection)?,
        word_spacing: settings::WORD_SPACING.read(connection)?,
        letter_spacing: settings::LETTER_SPACING.read(connection)?,
        column_width: settings::COLUMN_WIDTH.read(connection)?,
        margins: settings::MARGINS.read(connection)?,
        justify: settings::JUSTIFY.read(connection)?,
        hyphenate: settings::HYPHENATE.read(connection)?,
        layout: settings::LAYOUT.read(connection)?,
        background: settings::BACKGROUND.read(connection)?,
        text_font: settings::TEXT_FONT.read(connection)?,
        heading_font: settings::HEADING_FONT.read(connection)?,
        code_font: settings::CODE_FONT.read(connection)?,
        search_engine: settings::SEARCH_ENGINE.read(connection)?,
    })
}

/// Stores every setting of `settings` that differs from what is stored, and
/// answers the keys that it changed (an empty list says that nothing did, and
/// so that there is no event to say): a key whose value is the same is not
/// written, so that changing the size leaves the other fourteen rows as they
/// are. The value of a setting cannot be out of its range (the types hold only
/// values in it), so nothing here checks one. The caller gives a transaction:
/// a write stands or falls with it.
pub fn write(
    connection: &Connection,
    settings: &ReaderSettings,
) -> Result<Vec<&'static str>, LibraryError> {
    let mut changed = Vec::new();
    put(connection, &settings::SIZE, &settings.size, &mut changed)?;
    put(
        connection,
        &settings::LINE_HEIGHT,
        &settings.line_height,
        &mut changed,
    )?;
    put(
        connection,
        &settings::PARAGRAPH_SPACING,
        &settings.paragraph_spacing,
        &mut changed,
    )?;
    put(
        connection,
        &settings::WORD_SPACING,
        &settings.word_spacing,
        &mut changed,
    )?;
    put(
        connection,
        &settings::LETTER_SPACING,
        &settings.letter_spacing,
        &mut changed,
    )?;
    put(
        connection,
        &settings::COLUMN_WIDTH,
        &settings.column_width,
        &mut changed,
    )?;
    put(
        connection,
        &settings::MARGINS,
        &settings.margins,
        &mut changed,
    )?;
    put(
        connection,
        &settings::JUSTIFY,
        &settings.justify,
        &mut changed,
    )?;
    put(
        connection,
        &settings::HYPHENATE,
        &settings.hyphenate,
        &mut changed,
    )?;
    put(
        connection,
        &settings::LAYOUT,
        &settings.layout,
        &mut changed,
    )?;
    put(
        connection,
        &settings::BACKGROUND,
        &settings.background,
        &mut changed,
    )?;
    put(
        connection,
        &settings::TEXT_FONT,
        &settings.text_font,
        &mut changed,
    )?;
    put(
        connection,
        &settings::HEADING_FONT,
        &settings.heading_font,
        &mut changed,
    )?;
    put(
        connection,
        &settings::CODE_FONT,
        &settings.code_font,
        &mut changed,
    )?;
    put(
        connection,
        &settings::SEARCH_ENGINE,
        &settings.search_engine,
        &mut changed,
    )?;
    Ok(changed)
}

/// Reads the settings, lets `change` change them and writes what it left, all
/// on `connection` (a transaction, so that it is one step): the answer is what
/// is stored now, and the keys that changed. Two changes that follow each
/// other are two steps, each from what the one before left; and a change that
/// leaves the settings as they were writes nothing and answers no key.
///
/// A stored value that does not read is the default to `change`, and it stays
/// as it is unless the change leaves a value that differs from what was read:
/// going back to the default over a value that does not read writes nothing, so
/// that the value is not lost by a change of another setting nor by this one.
pub fn change(
    connection: &Connection,
    change: impl FnOnce(&mut ReaderSettings),
) -> Result<(ReaderSettings, Vec<&'static str>), LibraryError> {
    let mut settings = read(connection)?;
    change(&mut settings);
    let changed = write(connection, &settings)?;
    Ok((settings, changed))
}

/// Writes `value` under `setting` unless that is what it reads as, and says
/// the key in `changed` when it did.
fn put<T>(
    connection: &Connection,
    setting: &Setting<T>,
    value: &T,
    changed: &mut Vec<&'static str>,
) -> Result<(), LibraryError>
where
    T: Serialize + DeserializeOwned + PartialEq,
{
    if setting.read(connection)? != *value {
        setting.write(connection, value)?;
        changed.push(setting.key());
    }
    Ok(())
}

/// Whether the toast of the first time in Zen mode ("Press Esc to leave Zen
/// mode") has been shown. It is no setting of the reader, and is not in
/// [`ReaderSettings`].
pub fn zen_hint_seen(connection: &Connection) -> Result<bool, LibraryError> {
    settings::ZEN_HINT_SEEN.read(connection)
}

/// Remembers that the toast of Zen mode was shown, for good.
pub fn mark_zen_hint_seen(connection: &Connection) -> Result<(), LibraryError> {
    settings::ZEN_HINT_SEEN.write(connection, &true)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::error::Error;

    use super::*;
    use crate::library::testing::empty_library;
    use crate::reader::engine::{SearchAddress, SearchEngine};
    use crate::reader::settings::{
        Background, ColumnWidth, FontFamily, Layout, LetterSpacing, LineHeight, Margins,
        ParagraphSpacing, TextFont, TextSize, WordSpacing, ZEN_HINT_SEEN,
    };
    use crate::testing::logged;

    type TestResult = Result<(), Box<dyn Error>>;

    /// Every key of the reader, in the order of the table of the contract.
    const KEYS: [&str; 15] = [
        "reader.size",
        "reader.line_height",
        "reader.paragraph_spacing",
        "reader.word_spacing",
        "reader.letter_spacing",
        "reader.column_width",
        "reader.margins",
        "reader.justify",
        "reader.hyphenate",
        "reader.layout",
        "reader.background",
        "reader.text_font",
        "reader.heading_font",
        "reader.code_font",
        "reader.search_engine",
    ];

    /// The eight of the Text Layout page, which "Reset to Defaults" brings back.
    const TEXT_LAYOUT: [&str; 8] = [
        "reader.line_height",
        "reader.paragraph_spacing",
        "reader.word_spacing",
        "reader.letter_spacing",
        "reader.column_width",
        "reader.margins",
        "reader.justify",
        "reader.hyphenate",
    ];

    /// Every setting away from its default.
    fn tuned() -> ReaderSettings {
        ReaderSettings {
            size: TextSize::new(135).unwrap(),
            line_height: LineHeight::new(1.9).unwrap(),
            paragraph_spacing: ParagraphSpacing::new(0.25).unwrap(),
            word_spacing: WordSpacing::new(15.0).unwrap(),
            letter_spacing: LetterSpacing::new(-1.0).unwrap(),
            column_width: ColumnWidth::new(80.0).unwrap(),
            margins: Margins::new(60.0).unwrap(),
            justify: true,
            hyphenate: false,
            layout: Layout::TwoColumns,
            background: Background::Sepia,
            text_font: TextFont::Custom(FontFamily::new("Vollkorn").unwrap()),
            heading_font: Some(TextFont::Inter),
            code_font: Some(FontFamily::new("Fira Code").unwrap()),
            search_engine: SearchEngine::Custom(
                SearchAddress::new("https://search.example.org/?q=%s").unwrap(),
            ),
        }
    }

    /// The rows of the table, by key, each value in bytes (a damaged one may
    /// not be UTF-8).
    fn rows(connection: &Connection) -> BTreeMap<String, Vec<u8>> {
        let mut statement = connection
            .prepare("SELECT key, CAST(value AS BLOB) FROM settings")
            .unwrap();
        statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    fn store_raw(connection: &Connection, key: &str, text: &[u8]) {
        connection
            .execute(
                "INSERT INTO settings (key, value) VALUES (?1, CAST(?2 AS TEXT))
                 ON CONFLICT (key) DO UPDATE SET value = excluded.value",
                (key, text),
            )
            .unwrap();
    }

    #[test]
    fn the_first_read_gives_the_defaults_and_writes_nothing() -> TestResult {
        let connection = empty_library()?;
        assert_eq!(read(&connection)?, ReaderSettings::default());
        assert!(!zen_hint_seen(&connection)?);
        assert!(rows(&connection).is_empty());
        Ok(())
    }

    #[test]
    fn what_is_written_is_what_is_read() -> TestResult {
        let connection = empty_library()?;
        let settings = tuned();
        write(&connection, &settings)?;
        assert_eq!(read(&connection)?, settings);
        // And back to the defaults.
        write(&connection, &ReaderSettings::default())?;
        assert_eq!(read(&connection)?, ReaderSettings::default());
        Ok(())
    }

    #[test]
    fn each_setting_is_a_key_of_its_own_in_the_form_the_contract_fixes() -> TestResult {
        let connection = empty_library()?;
        write(&connection, &tuned())?;
        let expected: BTreeMap<String, Vec<u8>> = [
            ("reader.size", r"135"),
            ("reader.line_height", r"1.9"),
            ("reader.paragraph_spacing", r"0.25"),
            ("reader.word_spacing", r"15"),
            ("reader.letter_spacing", r"-1"),
            ("reader.column_width", r"80"),
            ("reader.margins", r"60"),
            ("reader.justify", r"true"),
            ("reader.hyphenate", r"false"),
            ("reader.layout", r#""two""#),
            ("reader.background", r#""sepia""#),
            ("reader.text_font", r#"{"custom":"Vollkorn"}"#),
            ("reader.heading_font", r#""inter""#),
            ("reader.code_font", r#""Fira Code""#),
            (
                "reader.search_engine",
                r#"{"custom":"https://search.example.org/?q=%s"}"#,
            ),
        ]
        .into_iter()
        .map(|(key, text)| (key.to_owned(), text.as_bytes().to_vec()))
        .collect();
        assert_eq!(rows(&connection), expected);
        assert_eq!(rows(&connection).keys().count(), KEYS.len());
        Ok(())
    }

    #[test]
    fn a_write_says_the_keys_that_it_changed_in_the_order_of_the_table() -> TestResult {
        let connection = empty_library()?;
        // Everything is away from its default: all fifteen are written.
        assert_eq!(write(&connection, &tuned())?, KEYS);
        // Nothing changed: no key.
        assert!(write(&connection, &tuned())?.is_empty());
        let mut settings = tuned();
        settings.layout = Layout::Paged;
        settings.hyphenate = true;
        assert_eq!(
            write(&connection, &settings)?,
            ["reader.hyphenate", "reader.layout"]
        );
        // A first write of the defaults writes nothing: it is what is read.
        let connection = empty_library()?;
        assert!(write(&connection, &ReaderSettings::default())?.is_empty());
        Ok(())
    }

    #[test]
    fn a_change_to_one_setting_changes_its_row_and_no_other() -> TestResult {
        let connection = empty_library()?;
        write(&connection, &tuned())?;
        let before = rows(&connection);
        let mut settings = tuned();
        settings.size = TextSize::new(150).unwrap();
        write(&connection, &settings)?;
        let after = rows(&connection);
        let differ: Vec<_> = KEYS
            .iter()
            .filter(|key| before[**key] != after[**key])
            .collect();
        assert_eq!(differ, [&"reader.size"]);
        assert_eq!(read(&connection)?, settings);
        Ok(())
    }

    #[test]
    fn a_setting_that_did_not_change_is_not_written() -> TestResult {
        // The same value in a form of its own: written again, it would be
        // normalized, so a row that stays as it is was not written.
        let connection = empty_library()?;
        store_raw(&connection, "reader.layout", br#" "paged" "#);
        store_raw(&connection, "reader.justify", b"true  ");
        let mut settings = read(&connection)?;
        assert_eq!(settings.layout, Layout::Paged);
        assert!(settings.justify);
        settings.size = TextSize::new(80).unwrap();
        write(&connection, &settings)?;
        let stored = rows(&connection);
        assert_eq!(stored["reader.layout"], br#" "paged" "#);
        assert_eq!(stored["reader.justify"], b"true  ");
        assert_eq!(stored["reader.size"], b"80");
        // Nor are the defaults that nobody changed.
        assert_eq!(stored.len(), 3);
        Ok(())
    }

    #[test]
    fn a_value_that_cannot_be_read_gives_the_default_of_that_setting_alone() -> TestResult {
        let bad: [(&str, &[u8]); 15] = [
            ("reader.size", b"105"),
            ("reader.line_height", b"3.5"),
            ("reader.paragraph_spacing", b"0.3"),
            ("reader.word_spacing", b"7"),
            ("reader.letter_spacing", b"\"wide\""),
            ("reader.column_width", b"1000"),
            ("reader.margins", b"-12"),
            ("reader.justify", b"\"yes\""),
            ("reader.hyphenate", b"[true]"),
            ("reader.layout", br#""spread""#),
            ("reader.background", b"null"),
            ("reader.text_font", br#"{"custom":""}"#),
            ("reader.heading_font", b"{not json"),
            ("reader.code_font", b"\"\\u0000\""),
            ("reader.search_engine", br#"{"custom":"ftp://x/%s"}"#),
        ];
        let defaults = ReaderSettings::default();
        let full = tuned();
        for (key, text) in bad {
            let connection = empty_library()?;
            write(&connection, &full)?;
            store_raw(&connection, key, text);
            let (settings, log) = logged(|| read(&connection));
            let settings = settings?;
            let case = format!("{key}: {}", text.escape_ascii());
            // The one that cannot be read is the default, and the rest are kept.
            let expected = match key {
                "reader.size" => ReaderSettings {
                    size: defaults.size,
                    ..full.clone()
                },
                "reader.line_height" => ReaderSettings {
                    line_height: defaults.line_height,
                    ..full.clone()
                },
                "reader.paragraph_spacing" => ReaderSettings {
                    paragraph_spacing: defaults.paragraph_spacing,
                    ..full.clone()
                },
                "reader.word_spacing" => ReaderSettings {
                    word_spacing: defaults.word_spacing,
                    ..full.clone()
                },
                "reader.letter_spacing" => ReaderSettings {
                    letter_spacing: defaults.letter_spacing,
                    ..full.clone()
                },
                "reader.column_width" => ReaderSettings {
                    column_width: defaults.column_width,
                    ..full.clone()
                },
                "reader.margins" => ReaderSettings {
                    margins: defaults.margins,
                    ..full.clone()
                },
                "reader.justify" => ReaderSettings {
                    justify: defaults.justify,
                    ..full.clone()
                },
                "reader.hyphenate" => ReaderSettings {
                    hyphenate: defaults.hyphenate,
                    ..full.clone()
                },
                "reader.layout" => ReaderSettings {
                    layout: defaults.layout,
                    ..full.clone()
                },
                "reader.background" => ReaderSettings {
                    background: defaults.background,
                    ..full.clone()
                },
                "reader.text_font" => ReaderSettings {
                    text_font: defaults.text_font.clone(),
                    ..full.clone()
                },
                "reader.heading_font" => ReaderSettings {
                    heading_font: defaults.heading_font.clone(),
                    ..full.clone()
                },
                "reader.code_font" => ReaderSettings {
                    code_font: defaults.code_font.clone(),
                    ..full.clone()
                },
                "reader.search_engine" => ReaderSettings {
                    search_engine: defaults.search_engine.clone(),
                    ..full.clone()
                },
                _ => unreachable!(),
            };
            assert_eq!(settings, expected, "{case}");
            // The log names the key and nothing of the value.
            assert_eq!(
                log,
                format!(
                    "message=a stored setting could not be read: its default is used key={key:?}\n"
                ),
                "{case}"
            );
            // It is kept as it is until a write replaces it.
            assert_eq!(rows(&connection)[key], text, "{case}");
        }
        Ok(())
    }

    #[test]
    fn a_value_that_cannot_be_read_is_never_written_over_by_the_change_of_another() -> TestResult {
        // A newer Lectern's value, a cut one, or one of another kind: the
        // setting reads as its default, and a change of the size (or of the
        // other thirteen) must leave the row as it is.
        let unreadable: [&[u8]; 4] = [
            br#"{"version":2,"value":1}"#,
            br#"{"version": 2, "va"#,
            b"\"a string\"",
            b"",
        ];
        for key in KEYS {
            for text in unreadable {
                let connection = empty_library()?;
                store_raw(&connection, key, text);
                // Another setting changes: here a different one than `key`.
                let (_, changed) = change(&connection, |settings| {
                    if key == "reader.size" {
                        settings.margins = Margins::new(60.0).unwrap();
                    } else {
                        settings.size = TextSize::new(150).unwrap();
                    }
                })?;
                assert_eq!(changed.len(), 1, "{key}");
                assert_ne!(changed, [key], "{key}");
                assert_eq!(
                    rows(&connection)[key],
                    text,
                    "{key}: {}",
                    text.escape_ascii()
                );
            }
        }
        Ok(())
    }

    #[test]
    fn the_hint_and_the_unknown_keys_of_a_newer_lectern_are_left_alone() -> TestResult {
        let connection = empty_library()?;
        store_raw(&connection, "reader.something_new", br#"{"kept":[1,2,3]}"#);
        store_raw(&connection, "reader.fonts", br#"{"version":2}"#);
        write(&connection, &tuned())?;
        change(&connection, |settings| settings.justify = false)?;
        let stored = rows(&connection);
        assert_eq!(stored["reader.something_new"], br#"{"kept":[1,2,3]}"#);
        assert_eq!(stored["reader.fonts"], br#"{"version":2}"#);
        Ok(())
    }

    #[test]
    fn a_failure_of_the_database_is_an_error_and_not_a_default() -> TestResult {
        let connection = rusqlite::Connection::open_in_memory()?;
        assert_eq!(read(&connection), Err(LibraryError::Statement));
        // A write of nothing that differs is no write at all, so it is the
        // read of what is there that fails.
        assert_eq!(
            write(&connection, &ReaderSettings::default()),
            Err(LibraryError::Statement)
        );
        assert_eq!(zen_hint_seen(&connection), Err(LibraryError::Statement));
        assert_eq!(
            mark_zen_hint_seen(&connection),
            Err(LibraryError::Statement)
        );
        Ok(())
    }

    #[test]
    fn reset_to_defaults_of_the_text_layout_writes_the_eight_and_no_other() -> TestResult {
        let connection = empty_library()?;
        let mut settings = tuned();
        write(&connection, &settings)?;
        mark_zen_hint_seen(&connection)?;
        let before = rows(&connection);

        settings.reset_text_layout();
        write(&connection, &settings)?;
        let after = rows(&connection);

        let mut expected = tuned();
        expected.reset_text_layout();
        assert_eq!(read(&connection)?, expected);
        for key in KEYS.iter().chain(["reader.zen_hint_seen"].iter()) {
            assert_eq!(
                before[*key] != after[*key],
                TEXT_LAYOUT.contains(key),
                "{key}"
            );
        }
        // What the eight say now is the default's own form.
        assert_eq!(after["reader.line_height"], b"1.6");
        assert_eq!(after["reader.paragraph_spacing"], b"1.0");
        assert_eq!(after["reader.hyphenate"], b"true");
        assert_eq!(after["reader.justify"], b"false");
        Ok(())
    }

    #[test]
    fn a_change_is_made_on_what_is_stored_and_says_whether_it_changed_anything() -> TestResult {
        let connection = empty_library()?;
        // Two steps of Ctrl+=, each from what the one before left.
        for percent in [110, 120] {
            let (now, changed) = change(&connection, |settings| {
                settings.size = settings.size.up().unwrap();
            })?;
            assert_eq!(changed, ["reader.size"]);
            assert_eq!(now.size.percent(), percent);
            assert_eq!(read(&connection)?, now);
        }
        // A change that leaves it as it was writes nothing.
        let before = rows(&connection);
        let (now, changed) = change(&connection, |settings| {
            settings.size = TextSize::new(120).unwrap();
        })?;
        assert!(changed.is_empty());
        assert_eq!(now.size.percent(), 120);
        assert_eq!(rows(&connection), before);
        // Only what the closure changed is written.
        let (_, changed) = change(&connection, |settings| settings.justify = true)?;
        assert_eq!(changed, ["reader.justify"]);
        let after = rows(&connection);
        let differ: Vec<_> = after
            .iter()
            .filter(|(key, value)| before.get(*key) != Some(*value))
            .map(|(key, _)| key.as_str())
            .collect();
        assert_eq!(differ, ["reader.justify"]);
        Ok(())
    }

    #[test]
    fn a_change_that_cannot_be_written_is_an_error_and_the_closure_is_not_trusted() -> TestResult {
        let connection = full()?;
        assert_eq!(
            change(&connection, |settings| settings.justify = true),
            Err(FULL)
        );
        assert!(!read(&connection)?.justify);
        Ok(())
    }

    #[test]
    fn the_hint_of_zen_mode_is_not_a_reading_setting() -> TestResult {
        let connection = empty_library()?;
        assert!(!zen_hint_seen(&connection)?);
        write(&connection, &tuned())?;
        assert!(!zen_hint_seen(&connection)?);

        mark_zen_hint_seen(&connection)?;
        assert!(zen_hint_seen(&connection)?);
        assert_eq!(rows(&connection)["reader.zen_hint_seen"], b"true");
        assert_eq!(ZEN_HINT_SEEN.key(), "reader.zen_hint_seen");
        // It is for good: marking again changes nothing, and no write of the
        // settings takes it back.
        mark_zen_hint_seen(&connection)?;
        write(&connection, &ReaderSettings::default())?;
        assert!(zen_hint_seen(&connection)?);
        // And it is not in what is read.
        assert_eq!(read(&connection)?, ReaderSettings::default());
        Ok(())
    }

    #[test]
    fn a_write_that_does_not_commit_changes_nothing() -> TestResult {
        let mut connection = empty_library()?;
        write(&connection, &tuned())?;
        let before = rows(&connection);
        {
            let transaction = connection.transaction()?;
            write(&transaction, &ReaderSettings::default())?;
            assert_eq!(read(&transaction)?, ReaderSettings::default());
            // Dropped, never committed.
        }
        assert_eq!(rows(&connection), before);
        assert_eq!(read(&connection)?, tuned());
        Ok(())
    }

    /// A library with no room for one more page, as a full disk leaves it
    /// (`SQLITE_FULL`, which is what a write that cannot grow the file gets):
    /// the file cannot be made to fail by a limit of the process, for it is in
    /// WAL mode and its index file does not open under `ulimit -f 0`.
    fn full() -> Result<Connection, Box<dyn Error>> {
        let connection = empty_library()?;
        let pages: i64 = connection.query_row("PRAGMA page_count", [], |row| row.get(0))?;
        connection.pragma_update(None, "max_page_count", pages)?;
        // Fill the last page, with ever smaller rows, until not even one fits.
        for size in [1000, 100, 10, 1] {
            let mut filler = 0u32;
            loop {
                let inserted = connection.execute(
                    "INSERT INTO settings (key, value) VALUES (?1, printf('%*s', ?2, 'x'))",
                    (format!("filler.{size}.{filler}"), size),
                );
                match inserted {
                    Ok(_) => filler += 1,
                    Err(error) => {
                        assert_eq!(LibraryError::from(error), FULL);
                        break;
                    }
                }
            }
        }
        Ok(connection)
    }

    const FULL: LibraryError = LibraryError::Sqlite { code: 13 };

    #[test]
    fn a_write_that_does_not_fit_is_an_error_and_changes_nothing() -> TestResult {
        let mut connection = full()?;
        assert_eq!(mark_zen_hint_seen(&connection), Err(FULL));
        let before = rows(&connection);
        let result = (|| -> Result<(), LibraryError> {
            let transaction = connection.transaction()?;
            write(&transaction, &tuned())?;
            transaction.commit()?;
            Ok(())
        })();
        assert_eq!(result, Err(FULL));
        // The rows are what they were, and so is what is read: nothing is kept
        // in memory.
        assert_eq!(rows(&connection), before);
        assert_eq!(read(&connection)?, ReaderSettings::default());
        assert!(!zen_hint_seen(&connection)?);
        Ok(())
    }
}
