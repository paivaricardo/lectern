// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The text of an item, to read offline: store, read and delete it (with its
//! plain text, which the search indexes), mark it unavailable, and find the
//! items that have none, or put one off. Written by TAR-054.
//!
//! Each function takes the connection that a closure of
//! [`Library::call`](super::connection::Library::call) has, so that a caller
//! can put several writes in one transaction. Each one writes with a single
//! statement: it is whole or not at all even outside a transaction.

use jiff::{SignedDuration, Timestamp};
use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ValueRef};
use rusqlite::{params, Connection, Row};

use super::types::{Content, ContentSource, ContentState, Instant, ItemId, Residence};
use super::LibraryError;
use crate::instapaper::types::BookmarkId;

/// What the library has of an item's text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Text {
    /// Nothing yet: it was never fetched, or no attempt got an answer.
    NotFetched,
    /// The text cannot be had ([`mark_unavailable`]).
    Unavailable,
    /// The text, to read.
    Ready(Content),
}

/// The text of the item `id`; [`LibraryError::NotFound`] when there is no
/// such item, which is not the same as an item with no text yet.
///
/// A damaged row is [`LibraryError::InvalidData`], until a new [`store`]
/// writes over it.
pub fn get(connection: &Connection, id: ItemId) -> Result<Text, LibraryError> {
    Ok(connection
        .prepare_cached(
            "SELECT content.state, content.markdown, content.plain_text, content.words,
                    content.paywalled, content.direction, content.language, content.images,
                    content.source, content.fetched_at
             FROM items LEFT JOIN content ON content.item_id = items.id
             WHERE items.id = ?1",
        )?
        .query_row([id], from_row)?)
}

/// The text in a row of [`get`].
fn from_row(row: &Row<'_>) -> rusqlite::Result<Text> {
    Ok(match row.get(0)? {
        None => Text::NotFetched,
        Some(ContentState::Unavailable) => Text::Unavailable,
        Some(ContentState::Ready) => Text::Ready(Content {
            markdown: row.get(1)?,
            plain_text: row.get(2)?,
            words: row.get(3)?,
            paywalled: row.get(4)?,
            direction: row.get(5)?,
            language: row.get(6)?,
            images: row.get::<_, Images>(7)?.0,
            source: row.get(8)?,
            fetched_at: row.get::<_, Instant>(9)?.0,
        }),
    })
}

/// The images of a text, read from their JSON array.
pub(super) struct Images(pub(super) Vec<String>);

impl FromSql for Images {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        // serde's error can quote the list: it is dropped here.
        serde_json::from_str(value.as_str()?)
            .map(Self)
            .map_err(|_| FromSqlError::InvalidType)
    }
}

/// Stores the text of the item `id`, in place of the one it has, if any, or
/// of its mark of unavailable. Its time is kept to the second.
///
/// The new text replaces the old one whole: the language, the direction, the
/// words and the images describe the text they came with, so what `content`
/// lacks is not kept from the old one.
///
/// When the plain text is the one already stored, it is not indexed again
/// for the search. The images of the item are to be fetched again
/// ([`images::unfetched`](super::images::unfetched)), as they may be others.
pub fn store(connection: &Connection, id: ItemId, content: &Content) -> Result<(), LibraryError> {
    let images = serde_json::to_string(&content.images)
        .map_err(|error| rusqlite::Error::ToSqlConversionFailure(error.into()))?;
    let values = params![
        id,
        content.plain_text,
        content.markdown,
        content.words,
        content.paywalled,
        content.direction,
        content.language,
        images,
        content.source,
        Instant(content.fetched_at),
    ];
    // An update that names `plain_text` indexes the item's whole text again,
    // even with the same value, so this one does not name it.
    let same_text = connection
        .prepare_cached(
            "UPDATE content SET (
                 state, markdown, words, paywalled, direction, language, images, source, fetched_at
             ) = ('ready', ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             WHERE item_id = ?1 AND plain_text = ?2",
        )?
        .execute(values)?;
    if same_text == 0 {
        connection
            .prepare_cached(
                "INSERT INTO content (
                     item_id, state, plain_text, markdown, words, paywalled, direction,
                     language, images, source, fetched_at
                 )
                 VALUES (?1, 'ready', ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                 ON CONFLICT (item_id) DO UPDATE SET
                     state = excluded.state,
                     plain_text = excluded.plain_text,
                     markdown = excluded.markdown,
                     words = excluded.words,
                     paywalled = excluded.paywalled,
                     direction = excluded.direction,
                     language = excluded.language,
                     images = excluded.images,
                     source = excluded.source,
                     fetched_at = excluded.fetched_at",
            )?
            .execute(values)?;
    }
    Ok(())
}

/// Records that the text of the item `id` cannot be had: the attempt at `at`
/// found none, in Instapaper's parse (its 400) or in Lectern's own
/// extraction (`source`). The item is then no longer in [`unfetched`].
///
/// This never erases a text: when the item has one, from an earlier attempt,
/// the text stays as it is, with its source and its time.
///
/// The mark outlives its reason. Lectern's extraction can mark a save that
/// waits in the outbox, with a URL and no bookmark id; the bookmark it then
/// gets has a parse of its own, and nothing would ever try it. So whoever
/// gives a marked item a bookmark, or another URL, calls
/// [`unmark_unavailable`] in the same transaction.
///
/// Like [`postpone`], this takes only the id: the caller checks, in the same
/// transaction, that the item still has the `url` and `remote_id` that it
/// tried, or the mark of the old address lands on the new home.
pub fn mark_unavailable(
    connection: &Connection,
    id: ItemId,
    source: ContentSource,
    at: Timestamp,
) -> Result<(), LibraryError> {
    connection.execute(
        "INSERT INTO content (item_id, state, plain_text, source, fetched_at)
         VALUES (?1, 'unavailable', '', ?2, ?3)
         ON CONFLICT (item_id) DO UPDATE SET
             source = excluded.source,
             fetched_at = excluded.fetched_at
         WHERE content.state = 'unavailable'",
        params![id, source, Instant(at)],
    )?;
    Ok(())
}

/// Takes the mark of [`mark_unavailable`] off the item `id`, which has then no
/// text yet: the item got somewhere else to fetch it from, or the user asked
/// for another attempt and it cannot be now. One made at once does not need
/// this, as [`store`] writes over the mark.
///
/// The prefetch finds the item again only if it is one that [`unfetched`]
/// lists: in the Archive, and not in Favorites, it waits to be opened (DEC-055).
/// This does nothing to a text, or to an item with no mark.
pub fn unmark_unavailable(connection: &Connection, id: ItemId) -> Result<(), LibraryError> {
    connection.execute(
        "DELETE FROM content WHERE item_id = ?1 AND state = 'unavailable'",
        [id],
    )?;
    Ok(())
}

/// What the library has of an item's text, without the text: for the footer
/// of a row, which says "Not downloaded" or the minutes to read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stored {
    /// The text is there, with the words it has when they were counted.
    Ready { words: Option<u32> },
    /// The text cannot be had ([`mark_unavailable`]).
    Unavailable,
}

/// What the library has of the texts of `ids`, in one query that reads no
/// Markdown. An item that has no text yet, or is not in the library, is not
/// in the answer.
pub fn stored(
    connection: &Connection,
    ids: &[ItemId],
) -> Result<std::collections::HashMap<ItemId, Stored>, LibraryError> {
    // One parameter, whatever the number of items: SQLite limits the others.
    let list = serde_json::to_string(&ids.iter().map(|id| id.0).collect::<Vec<_>>())
        .map_err(|_| LibraryError::Statement)?;
    let mut statement = connection.prepare_cached(
        "SELECT item_id, state, words FROM content
         WHERE item_id IN (SELECT value FROM json_each(?1))",
    )?;
    let rows = statement.query_map([list], |row| {
        let state: ContentState = row.get(1)?;
        let words: Option<i64> = row.get(2)?;
        Ok((
            row.get::<_, ItemId>(0)?,
            match state {
                ContentState::Unavailable => Stored::Unavailable,
                ContentState::Ready => Stored::Ready {
                    words: words.and_then(|words| u32::try_from(words).ok()),
                },
            },
        ))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Deletes the text of the item `id`, or its mark; with neither, it does
/// nothing. The item stays.
///
/// The library never calls this by itself: an archived item keeps its text
/// (DEC-055), and a deleted item takes its text with it.
pub fn delete(connection: &Connection, id: ItemId) -> Result<(), LibraryError> {
    connection.execute("DELETE FROM content WHERE item_id = ?1", [id])?;
    Ok(())
}

/// An item whose text is still to be fetched, and where it can come from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unfetched {
    pub id: ItemId,
    /// With the id, its place in the order.
    pub saved_at: Timestamp,
    /// Where the item lives: with the switch on, the text of one on
    /// Instapaper comes from its parse.
    pub residence: Residence,
    /// The bookmark to parse. An item on Instapaper has none until the outbox
    /// pushes it.
    pub remote_id: Option<BookmarkId>,
    /// The page to extract the article from. A private bookmark has none. An
    /// item in the list has at least one of the two.
    pub url: Option<String>,
    /// How many attempts failed ([`postpone`]).
    pub attempts: u32,
}

/// The items whose text and images are downloaded before they are opened, so
/// that they can be read offline (DEC-055): those out of the Archive, in a
/// folder or not, and the ones in Favorites, even archived. It is not the
/// filter of Inbox, which has no item in a folder (DEC-058).
pub(super) const KEPT_OFFLINE: &str = "(items.archived = 0 OR items.liked = 1)";

/// The longest that [`postpone`] may put an item off, for the text and for the
/// images alike: the caller never gives a `not_before` later than `now` plus
/// this (and cuts a longer wait, such as a server's `Retry-After`, down to it).
///
/// Both `unfetched` queries rely on it. A `not_before` further than this from
/// `now` cannot be an honest wait: it was written when the clock was far ahead,
/// and it would leave the item out for years once the clock is right. So such
/// an item is taken as due. The outbox of TAR-058 will do the same with its own
/// limit, also a day.
pub const LONGEST_WAIT: SignedDuration = SignedDuration::from_hours(24);

/// The query of [`unfetched`]. The index is `content` without the texts: the
/// rows of twenty thousand of them are some thousands of pages, read here only
/// to find that each one is there.
fn query() -> String {
    format!(
        "SELECT items.id, items.saved_at, items.residence, items.remote_id, items.url,
                ifnull(fetches.attempts, 0)
         FROM items
         LEFT JOIN fetches ON fetches.item_id = items.id AND fetches.kind = 'text'
         WHERE {KEPT_OFFLINE}
           AND (items.url IS NOT NULL OR items.remote_id IS NOT NULL)
           AND NOT EXISTS (
               SELECT 1 FROM content INDEXED BY content_items WHERE content.item_id = items.id
           )
           AND (fetches.not_before IS NULL OR fetches.not_before <= ?1
                OR fetches.not_before > ?1 + ?5)
           AND (items.saved_at, items.id) < (?2, ?3)
         ORDER BY items.saved_at DESC, items.id DESC
         LIMIT ?4"
    )
}

/// The items to fetch the text of now, so that it can be read offline: those
/// out of the Archive, in a folder or not, and the ones in Favorites, even
/// archived (DEC-055). At most `limit` of them, after the one given: the last
/// of the page before.
///
/// An item with a text is not here, nor is one marked unavailable, nor one
/// that [`postpone`] left for later than `now` (unless that is more than
/// [`LONGEST_WAIT`] away, which only a wrong clock can have written), nor one
/// with neither a URL nor a bookmark id. This last is a file that waits in the
/// outbox, a document or a book: there is nowhere to fetch it from, and its
/// text comes from whoever creates it.
///
/// The newest come first, as in the lists: they are the likeliest to be
/// opened next, and a first sync may be cut short. An item whose download
/// failed stays here until it is postponed, so a cycle goes through the pages
/// with `after`, and the next cycle begins again from `None`.
pub fn unfetched(
    connection: &Connection,
    now: Timestamp,
    after: Option<&Unfetched>,
    limit: u32,
) -> Result<Vec<Unfetched>, LibraryError> {
    // The first page begins after a place that no item can take.
    let (saved_at, id) = after.map_or((i64::MAX, i64::MAX), |last| {
        (last.saved_at.as_second(), last.id.0)
    });
    let mut statement = connection.prepare_cached(&query())?;
    let items = statement.query_map(
        params![Instant(now), saved_at, id, limit, LONGEST_WAIT.as_secs()],
        |row| {
            Ok(Unfetched {
                id: row.get(0)?,
                saved_at: row.get::<_, Instant>(1)?.0,
                residence: row.get(2)?,
                remote_id: row.get(3)?,
                url: row.get(4)?,
                attempts: row.get(5)?,
            })
        },
    )?;
    Ok(items.collect::<rusqlite::Result<_>>()?)
}

/// Records that an attempt at the text of the item `id` failed, and leaves it
/// out of [`unfetched`] until `not_before`. How long to wait, and when to give
/// up and call [`mark_unavailable`], is the caller's to say, but never more
/// than [`LONGEST_WAIT`] from now.
///
/// [`store`] and [`mark_unavailable`] forget the attempts: if the text is ever
/// to be fetched again, it is as if for the first time. Another `url` or
/// `remote_id` of the item forgets them too, as it is another place to fetch
/// the text from.
/// This does nothing to an item that got its text or its mark meanwhile, or
/// that is gone.
///
/// It takes only the id, so a failure at the old address can be charged to the
/// new home if the item got a bookmark or another URL while the attempt ran.
/// The caller checks, in the same transaction as this call, that the item still
/// has the `url` and `remote_id` that [`unfetched`] gave. The same goes for
/// [`mark_unavailable`].
pub fn postpone(
    connection: &Connection,
    id: ItemId,
    not_before: Timestamp,
) -> Result<(), LibraryError> {
    connection.execute(
        "INSERT INTO fetches (item_id, kind, attempts, not_before)
         SELECT items.id, 'text', 1, ?2 FROM items
         WHERE items.id = ?1
           AND NOT EXISTS (SELECT 1 FROM content WHERE content.item_id = items.id)
         ON CONFLICT DO UPDATE SET
             attempts = fetches.attempts + 1,
             not_before = excluded.not_before",
        params![id, Instant(not_before)],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::items::{self, NewItem};
    use crate::library::testing::{at, check_index, empty_library, plan, search};
    use crate::library::types::{Origin, TextDirection};
    use crate::testing::logged;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    /// The item most tests write the text of.
    const DESK: ItemId = ItemId(1);
    /// Another one, which no write may touch.
    const LAMP: ItemId = ItemId(2);
    /// An item that is not in the library.
    const GONE: ItemId = ItemId(9);

    /// A library with two items, and a text for the second.
    fn library() -> Result<Connection, Box<dyn std::error::Error>> {
        let connection = empty_library()?;
        connection.execute_batch(
            "INSERT INTO items (id, origin, residence, remote_id, url, title, saved_at)
             VALUES (1, 'instapaper', 'instapaper', 501, 'https://example.org/desk', 'A desk', 1),
                    (2, 'url', 'local', NULL, 'https://example.org/lamp', 'A lamp', 2);
             INSERT INTO content (item_id, state, markdown, plain_text, source, fetched_at)
             VALUES (2, 'ready', '*Brass*', 'Brass', 'local', 3);",
        )?;
        Ok(connection)
    }

    /// A text with every field filled in; the images are out of alphabetical
    /// order, and one is cited twice.
    fn full() -> Content {
        Content {
            markdown: "The **walnut** [desk](https://example.org/desk)".to_owned(),
            plain_text: "The walnut desk".to_owned(),
            words: Some(3),
            paywalled: true,
            direction: Some(TextDirection::RightToLeft),
            language: Some("en".to_owned()),
            images: ["z.png", "a.png", "m \"1\".png", "a.png"]
                .map(|name| format!("https://cdn.example.org/{name}"))
                .to_vec(),
            source: ContentSource::Instapaper,
            fetched_at: at(1_000),
        }
    }

    /// A text of which nothing else is known.
    fn bare(plain_text: &str) -> Content {
        Content {
            markdown: format!("# {plain_text}"),
            plain_text: plain_text.to_owned(),
            words: None,
            paywalled: false,
            direction: None,
            language: None,
            images: Vec::new(),
            source: ContentSource::Local,
            fetched_at: at(2_000),
        }
    }

    /// How many rows `write` changes, those the triggers change in the
    /// full-text index and in the tables behind it included.
    fn changes(
        connection: &Connection,
        write: impl FnOnce() -> Result<(), LibraryError>,
    ) -> Result<u64, LibraryError> {
        let before = connection.total_changes();
        write()?;
        Ok(connection.total_changes() - before)
    }

    // --- Store and read ------------------------------------------------------

    #[test]
    fn a_stored_text_is_read_back_whole() -> TestResult {
        let connection = library()?;
        for content in [full(), bare("Oak")] {
            let connection = library()?;
            store(&connection, DESK, &content)?;
            assert_eq!(get(&connection, DESK)?, Text::Ready(content));
            check_index(&connection)?;
        }
        assert_eq!(get(&connection, DESK)?, Text::NotFetched);
        Ok(())
    }

    #[test]
    fn an_item_that_is_not_there_has_no_text_and_takes_none() -> TestResult {
        let connection = library()?;
        assert_eq!(get(&connection, GONE), Err(LibraryError::NotFound));
        assert_eq!(
            store(&connection, GONE, &full()),
            Err(LibraryError::NotFound)
        );
        Ok(check_index(&connection)?)
    }

    /// With another plain text and with the same one, which are two ways to
    /// write.
    #[test]
    fn a_new_text_replaces_the_old_one_whole() -> TestResult {
        for plain_text in ["Oak", "The walnut desk"] {
            let connection = library()?;
            let lamp = get(&connection, LAMP)?;
            for content in [full(), bare(plain_text), full()] {
                store(&connection, DESK, &content)?;
                let found = search(&connection, "body:walnut")?;
                let expected: &[_] = if content.plain_text.contains("walnut") {
                    &[DESK]
                } else {
                    &[]
                };
                assert_eq!(found, expected);
                assert_eq!(get(&connection, DESK)?, Text::Ready(content));
                check_index(&connection)?;
            }
            assert_eq!(get(&connection, LAMP)?, lamp);
        }
        Ok(())
    }

    #[test]
    fn a_text_that_did_not_change_is_not_indexed_again() -> TestResult {
        let connection = library()?;
        let content = full();
        store(&connection, DESK, &content)?;

        // With no images, which would be one more row: what is to be fetched.
        let again = Content {
            markdown: "The walnut [desk](https://example.org/moved)".to_owned(),
            images: Vec::new(),
            fetched_at: at(5_000),
            ..content
        };
        let write = || store(&connection, DESK, &again);
        assert_eq!(changes(&connection, write)?, 1);
        assert_eq!(get(&connection, DESK)?, Text::Ready(again));

        // Only the very same text counts as the same: not another case, the
        // same length, or a space at the end.
        for (stored, other) in [("Oak", "oak"), ("Oak", "Elm"), ("Oak", "Oak ")] {
            store(&connection, DESK, &bare(stored))?;
            let write = || store(&connection, DESK, &bare(other));
            assert!(changes(&connection, write)? > 1, "{stored:?}, {other:?}");
            assert_eq!(get(&connection, DESK)?, Text::Ready(bare(other)));
            check_index(&connection)?;
        }
        Ok(())
    }

    #[test]
    fn a_write_belongs_to_the_callers_transaction() -> TestResult {
        let mut connection = library()?;
        for commit in [false, true] {
            let transaction = connection.transaction()?;
            transaction.execute("UPDATE items SET title = 'An oak desk' WHERE id = 1", [])?;
            store(&transaction, DESK, &full())?;
            assert_eq!(get(&transaction, DESK)?, Text::Ready(full()));
            if commit {
                transaction.commit()?;
            } else {
                drop(transaction);
            }
            let kept = commit.then_some(DESK);
            assert_eq!(search(&connection, "title:oak")?, Vec::from_iter(kept));
            assert_eq!(search(&connection, "body:walnut")?, Vec::from_iter(kept));
            assert_eq!(get(&connection, DESK)? == Text::Ready(full()), commit);
            check_index(&connection)?;
        }
        Ok(())
    }

    #[test]
    fn an_archived_item_keeps_its_text() -> TestResult {
        let connection = library()?;
        store(&connection, DESK, &full())?;
        connection.execute("UPDATE items SET archived = 1 WHERE id = 1", [])?;
        assert_eq!(get(&connection, DESK)?, Text::Ready(full()));
        assert_eq!(search(&connection, "body:walnut")?, [DESK]);
        Ok(check_index(&connection)?)
    }

    #[test]
    fn a_damaged_row_is_invalid_data_and_is_never_quoted() -> TestResult {
        let connection = library()?;
        // The schema refuses most of these; a damaged file does not ask it.
        connection.pragma_update(None, "ignore_check_constraints", true)?;
        for damage in [
            r#"images = '["https://example.org/private.png", 3]'"#,
            r#"images = '["https://example.org/private.png"'"#,
            r#"images = '"https://example.org/private.png"'"#,
            r#"images = '{"https://example.org/private.png": 1}'"#,
            "images = 'https://example.org/private.png'",
            "images = ''",
            "images = CAST(x'5b22ff225d' AS TEXT)",
            "direction = 'private'",
            "source = 'private'",
            "state = 'private'",
            "words = -1",
            "fetched_at = 9223372036854775807",
        ] {
            store(&connection, DESK, &full())?;
            connection.execute(
                &format!("UPDATE content SET {damage} WHERE item_id = 1"),
                [],
            )?;
            let (text, log) = logged(|| get(&connection, DESK));
            assert_eq!(text, Err(LibraryError::InvalidData), "{damage}");
            assert_eq!(log, "", "{damage}");
            // A new download mends it.
            store(&connection, DESK, &full())?;
            assert_eq!(get(&connection, DESK)?, Text::Ready(full()), "{damage}");
        }
        Ok(())
    }

    // --- Unavailable, and delete ----------------------------------------------

    #[test]
    fn a_text_that_cannot_be_had_is_marked() -> TestResult {
        let connection = library()?;
        mark_unavailable(&connection, DESK, ContentSource::Instapaper, at(10))?;
        assert_eq!(get(&connection, DESK)?, Text::Unavailable);
        assert_eq!(
            mark_unavailable(&connection, GONE, ContentSource::Instapaper, at(10)),
            Err(LibraryError::NotFound)
        );

        // The mark tells of the last attempt, and is not indexed again.
        let write = || mark_unavailable(&connection, DESK, ContentSource::Local, at(20));
        assert_eq!(changes(&connection, write)?, 1);
        let mark: (ContentState, String, ContentSource, i64) = connection.query_row(
            "SELECT state, plain_text, source, fetched_at FROM content WHERE item_id = 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )?;
        let expected = (
            ContentState::Unavailable,
            String::new(),
            ContentSource::Local,
            20,
        );
        assert_eq!(mark, expected);
        Ok(check_index(&connection)?)
    }

    #[test]
    fn a_failure_never_erases_a_text() -> TestResult {
        let connection = library()?;
        store(&connection, DESK, &full())?;
        let write = || mark_unavailable(&connection, DESK, ContentSource::Local, at(9_000));
        assert_eq!(changes(&connection, write)?, 0);
        assert_eq!(get(&connection, DESK)?, Text::Ready(full()));
        assert_eq!(search(&connection, "body:walnut")?, [DESK]);
        Ok(check_index(&connection)?)
    }

    /// An article of images alone has no plain text, like the mark.
    #[test]
    fn a_text_takes_the_place_of_the_mark() -> TestResult {
        for content in [full(), bare("")] {
            let connection = library()?;
            mark_unavailable(&connection, DESK, ContentSource::Instapaper, at(10))?;
            assert_eq!(get(&connection, DESK)?, Text::Unavailable);
            store(&connection, DESK, &content)?;
            assert_eq!(get(&connection, DESK)?, Text::Ready(content));
            check_index(&connection)?;
        }
        Ok(())
    }

    #[test]
    fn a_mark_is_taken_off_and_a_text_is_not() -> TestResult {
        let connection = library()?;
        let lamp = get(&connection, LAMP)?;
        mark_unavailable(&connection, DESK, ContentSource::Instapaper, at(10))?;
        assert_eq!(get(&connection, DESK)?, Text::Unavailable);
        for id in [DESK, LAMP, GONE] {
            unmark_unavailable(&connection, id)?;
            // With no mark left, it does nothing.
            unmark_unavailable(&connection, id)?;
        }
        assert_eq!(get(&connection, DESK)?, Text::NotFetched);
        assert_eq!(get(&connection, LAMP)?, lamp);
        Ok(check_index(&connection)?)
    }

    #[test]
    fn a_deleted_text_leaves_the_item_and_the_search() -> TestResult {
        let connection = library()?;
        let lamp = get(&connection, LAMP)?;
        for id in [DESK, GONE] {
            // With nothing to delete, it does nothing.
            delete(&connection, id)?;
        }
        store(&connection, DESK, &full())?;
        delete(&connection, DESK)?;
        assert_eq!(get(&connection, DESK)?, Text::NotFetched);
        assert_eq!(search(&connection, "body:walnut")?, []);
        assert_eq!(search(&connection, "title:desk")?, [DESK]);

        mark_unavailable(&connection, DESK, ContentSource::Instapaper, at(10))?;
        assert_eq!(get(&connection, DESK)?, Text::Unavailable);
        delete(&connection, DESK)?;
        assert_eq!(get(&connection, DESK)?, Text::NotFetched);
        assert_eq!(get(&connection, LAMP)?, lamp);
        Ok(check_index(&connection)?)
    }

    // --- What is left to fetch ------------------------------------------------

    /// What the prefetch downloads by itself (DEC-055), and what can be
    /// downloaded at all.
    #[test]
    fn the_prefetch_finds_what_is_kept_offline_and_has_no_text() -> TestResult {
        let cases = [
            ("in Inbox", "archived = 0", true),
            ("in a folder", "folder_id = 1", true),
            (
                "in a folder only in Lectern",
                "residence = 'local', remote_id = NULL, folder_id = 2",
                true,
            ),
            ("a favorite", "liked = 1", true),
            ("a favorite in a folder", "liked = 1, folder_id = 1", true),
            ("an archived favorite", "archived = 1, liked = 1", true),
            (
                "an archived favorite in a folder",
                "archived = 1, liked = 1, folder_id = 1",
                true,
            ),
            ("archived", "archived = 1", false),
            ("archived in a folder", "archived = 1, folder_id = 1", false),
            ("a bookmark with no URL", "url = NULL", true),
            (
                "a URL only in Lectern",
                "residence = 'local', remote_id = NULL",
                true,
            ),
            ("a save not on Instapaper yet", "remote_id = NULL", true),
            (
                "an entry of a feed",
                "origin = 'feed', residence = 'local', remote_id = NULL",
                true,
            ),
            (
                "a file not on Instapaper yet",
                "url = NULL, remote_id = NULL",
                false,
            ),
        ];
        for (name, change, expected) in cases {
            let connection = library()?;
            connection.execute_batch(&format!(
                "INSERT INTO folders (id, residence, remote_id, title, position)
                 VALUES (1, 'instapaper', 71, 'Someday', 1), (2, 'local', NULL, 'Only here', 2);
                 UPDATE items SET {change} WHERE id = 1;"
            ))?;
            let found = || -> Result<Vec<ItemId>, LibraryError> {
                let items = unfetched(&connection, at(0), None, 10)?;
                Ok(items.iter().map(|item| item.id).collect())
            };
            let expected = Vec::from_iter(expected.then_some(DESK));
            assert_eq!(found()?, expected, "{name}");

            mark_unavailable(&connection, DESK, ContentSource::Instapaper, at(10))?;
            assert_eq!(found()?, [], "{name}, marked");
            unmark_unavailable(&connection, DESK)?;
            assert_eq!(found()?, expected, "{name}, to try again");
            store(&connection, DESK, &full())?;
            assert_eq!(found()?, [], "{name}, with a text");
        }
        Ok(())
    }

    /// The outbox pushes a save that Lectern's extraction found no text for
    /// (TAR-058): the mark stays until the caller takes it off.
    #[test]
    fn a_marked_save_is_tried_again_once_it_has_its_bookmark() -> TestResult {
        let mut connection = library()?;
        let save = NewItem {
            url: Some("https://example.org/chair".to_owned()),
            ..NewItem::new(Origin::Url, Residence::Instapaper, at(5))
        };
        let (chair, _) = items::upsert(&connection, &save)?;
        mark_unavailable(&connection, chair, ContentSource::Local, at(10))?;

        let transaction = connection.transaction()?;
        items::set_on_instapaper(&transaction, chair, Some(BookmarkId(600)))?;
        assert_eq!(get(&transaction, chair)?, Text::Unavailable);
        let before = unfetched(&transaction, at(0), None, 10)?;
        assert!(before.iter().all(|item| item.id != chair));
        unmark_unavailable(&transaction, chair)?;
        transaction.commit()?;

        let next = unfetched(&connection, at(0), None, 1)?;
        let expected = Unfetched {
            id: chair,
            saved_at: at(5),
            residence: Residence::Instapaper,
            remote_id: Some(BookmarkId(600)),
            url: save.url,
            attempts: 0,
        };
        assert_eq!(next, [expected]);
        Ok(())
    }

    #[test]
    fn an_item_to_fetch_says_where_from() -> TestResult {
        let connection = library()?;
        delete(&connection, LAMP)?;
        let expected = [
            Unfetched {
                id: LAMP,
                saved_at: at(2),
                residence: Residence::Local,
                remote_id: None,
                url: Some("https://example.org/lamp".to_owned()),
                attempts: 0,
            },
            Unfetched {
                id: DESK,
                saved_at: at(1),
                residence: Residence::Instapaper,
                remote_id: Some(BookmarkId(501)),
                url: Some("https://example.org/desk".to_owned()),
                attempts: 0,
            },
        ];
        assert_eq!(unfetched(&connection, at(0), None, 10)?, expected);
        Ok(())
    }

    /// The ids of the items to fetch at `second`, and their failed attempts.
    fn to_fetch(connection: &Connection, second: i64) -> Result<Vec<(ItemId, u32)>, LibraryError> {
        let items = unfetched(connection, at(second), None, 10)?;
        Ok(Vec::from_iter(
            items.iter().map(|item| (item.id, item.attempts)),
        ))
    }

    #[test]
    fn a_failed_attempt_waits_for_its_time() -> TestResult {
        let connection = library()?;
        delete(&connection, LAMP)?;
        // The last wait is shorter than the one before it.
        for (attempt, time) in (1..).zip([100, 1_000, 500]) {
            postpone(&connection, DESK, at(time))?;
            assert_eq!(to_fetch(&connection, time - 1)?, [(LAMP, 0)]);
            assert_eq!(to_fetch(&connection, time)?, [(LAMP, 0), (DESK, attempt)]);
        }
        Ok(())
    }

    /// A text that arrives some other way, as when the user opens the item, or
    /// the mark, ends the attempts; and a failure that comes after it counts
    /// for nothing.
    #[test]
    fn a_text_or_a_mark_forgets_the_attempts() -> TestResult {
        type Write = fn(&Connection) -> Result<(), LibraryError>;
        let ends: [Write; 2] = [
            |connection| store(connection, DESK, &full()),
            |connection| mark_unavailable(connection, DESK, ContentSource::Local, at(10)),
        ];
        for end in ends {
            let connection = library()?;
            postpone(&connection, DESK, at(100))?;
            end(&connection)?;
            for id in [DESK, LAMP, GONE] {
                postpone(&connection, id, at(200))?;
            }
            assert_eq!(to_fetch(&connection, 1_000)?, []);
            for id in [DESK, LAMP] {
                delete(&connection, id)?;
            }
            assert_eq!(to_fetch(&connection, 0)?, [(LAMP, 0), (DESK, 0)]);
        }
        Ok(())
    }

    /// The text that the kept item gets was fetched with the duplicate.
    #[test]
    fn a_merge_forgets_the_attempts_only_when_it_brings_a_text() -> TestResult {
        for with_text in [false, true] {
            let mut connection = library()?;
            let save = NewItem {
                url: Some("https://example.org/short".to_owned()),
                ..NewItem::new(Origin::Url, Residence::Instapaper, at(5))
            };
            let (duplicate, _) = items::upsert(&connection, &save)?;
            postpone(&connection, DESK, at(100))?;
            if with_text {
                store(&connection, duplicate, &full())?;
            } else {
                postpone(&connection, duplicate, at(7))?;
            }
            let mut transaction = connection.transaction()?;
            items::merge(&mut transaction, duplicate, DESK)?;
            transaction.commit()?;
            let expected = Vec::from_iter((!with_text).then_some((DESK, 1)));
            assert_eq!(to_fetch(&connection, 99)?, []);
            assert_eq!(to_fetch(&connection, 100)?, expected);
            delete(&connection, DESK)?;
            assert_eq!(to_fetch(&connection, 0)?.is_empty(), !with_text);
        }
        Ok(())
    }

    /// The value is pinned here because the other limit of a day, the longest
    /// `Retry-After` that the client reports (`LONGEST_RETRY_AFTER` of
    /// `instapaper/client.rs`), is private to that module, and the tests of the
    /// waits use this constant itself. A shorter one would take a wait that is
    /// still honest for a wrong clock; the caller cuts its waits down to it.
    #[test]
    fn the_longest_wait_is_a_day() {
        assert_eq!(LONGEST_WAIT, SignedDuration::from_hours(24));
    }

    /// A clock that was far ahead wrote a wait of years; once it is right, the
    /// item is not left out for them.
    #[test]
    fn a_wait_longer_than_any_the_caller_gives_is_a_wrong_clock() -> TestResult {
        let connection = library()?;
        let longest = LONGEST_WAIT.as_secs();
        for (not_before, now, due) in [
            (longest, 0, false),
            (longest + 1, 0, true),
            (1_000 + longest, 1_000, false),
            (1_000 + longest + 1, 1_000, true),
            (50 * 365 * 24 * 3_600, 1_000, true),
            (500, 1_000, true),
        ] {
            postpone(&connection, DESK, at(not_before))?;
            assert_eq!(
                to_fetch(&connection, now)?.is_empty(),
                !due,
                "waiting until {not_before}, at {now}"
            );
        }
        Ok(())
    }

    /// The attempts at a source say nothing of the next one: a save that waits
    /// in the outbox is tried through its URL, and once it has a bookmark,
    /// through Instapaper's parse.
    #[test]
    fn a_new_home_starts_the_attempts_again() -> TestResult {
        /// A save on Instapaper that has a URL and no bookmark yet.
        const SAVE: ItemId = ItemId(3);
        /// A bookmark that has no URL yet.
        const BARE: ItemId = ItemId(4);
        /// What the pull brings of the desk, with `url`.
        fn desk(url: &str) -> NewItem {
            NewItem {
                remote_id: Some(BookmarkId(501)),
                url: Some(url.to_owned()),
                ..NewItem::new(Origin::Instapaper, Residence::Instapaper, at(1))
            }
        }
        type Write = fn(&Connection) -> Result<(), LibraryError>;
        // (the item, what is written, whether it is another home)
        let cases: [(ItemId, Write, bool); 7] = [
            (
                DESK,
                |c| items::upsert(c, &desk("https://example.org/desk")).map(drop),
                false,
            ),
            (
                DESK,
                |c| items::set_on_instapaper(c, DESK, Some(BookmarkId(501))),
                false,
            ),
            (DESK, |c| items::set_on_instapaper(c, DESK, None), false),
            (
                DESK,
                |c| items::upsert(c, &desk("https://example.org/moved")).map(drop),
                true,
            ),
            (DESK, |c| items::set_local_only(c, DESK), true),
            (
                SAVE,
                |c| items::set_on_instapaper(c, SAVE, Some(BookmarkId(600))),
                true,
            ),
            (
                BARE,
                |c| {
                    let bare = NewItem {
                        remote_id: Some(BookmarkId(700)),
                        url: Some("https://example.org/bare".to_owned()),
                        ..NewItem::new(Origin::Instapaper, Residence::Instapaper, at(6))
                    };
                    items::upsert(c, &bare).map(drop)
                },
                true,
            ),
        ];
        for (id, write, new_home) in cases {
            let connection = library()?;
            connection.execute(
                "INSERT INTO items (id, origin, residence, url, saved_at)
                 VALUES (3, 'url', 'instapaper', 'https://example.org/save', 5)",
                [],
            )?;
            connection.execute(
                "INSERT INTO items (id, origin, residence, remote_id, saved_at)
                 VALUES (4, 'instapaper', 'instapaper', 700, 6)",
                [],
            )?;
            // The images of the item do not wait for its text.
            connection.execute(
                "UPDATE items SET image_url = 'https://cdn.example.org/cover.jpg' WHERE id = ?1",
                [id],
            )?;
            for _ in 0..2 {
                postpone(&connection, id, at(100))?;
            }
            write(&connection)?;
            let images: i64 = connection.query_row(
                "SELECT count(*) FROM fetches WHERE item_id = ?1 AND kind = 'images'",
                [id],
                |row| row.get(0),
            )?;
            assert_eq!(images, 1);
            let expected = if new_home { (id, 0) } else { (id, 2) };
            let second = if new_home { 0 } else { 100 };
            assert!(to_fetch(&connection, second)?.contains(&expected));
        }
        Ok(())
    }

    /// Stores the items of `saved` (an id and a time each), with no text.
    fn put_items(connection: &Connection, saved: &[(i64, i64)]) -> rusqlite::Result<()> {
        for item in saved {
            connection.execute(
                "INSERT INTO items (id, origin, residence, url, saved_at)
                 VALUES (?1, 'url', 'local', 'https://example.org/', ?2)",
                *item,
            )?;
        }
        Ok(())
    }

    /// The ids come neither in the order of the times nor against it, and
    /// three items have the same time.
    #[test]
    fn the_newest_come_first_and_each_page_goes_on_from_the_last() -> TestResult {
        let connection = library()?;
        put_items(
            &connection,
            &[(13, 50), (11, 70), (15, 70), (12, 70), (14, 60), (16, 40)],
        )?;
        let next = |after: Option<&Unfetched>| unfetched(&connection, at(0), after, 2);
        let ids = |page: &[Unfetched]| page.iter().map(|item| item.id.0).collect::<Vec<_>>();

        let first = next(None)?;
        assert_eq!(ids(&first), [15, 12]);
        // The first page failed, and stays without a text; an item is saved
        // meanwhile, and the last of the page is deleted.
        put_items(&connection, &[(17, 99)])?;
        connection.execute("DELETE FROM items WHERE id = 12", [])?;
        let second = next(first.last())?;
        assert_eq!(ids(&second), [11, 14]);
        // This one went well.
        for item in &second {
            store(&connection, item.id, &bare("Oak"))?;
        }
        let third = next(second.last())?;
        assert_eq!(ids(&third), [13, 16]);
        let fourth = next(third.last())?;
        assert_eq!(ids(&fourth), [DESK.0]);
        assert_eq!(next(fourth.last())?, []);

        // The next cycle begins again, with what is still left.
        let all = unfetched(&connection, at(0), None, 10)?;
        assert_eq!(ids(&all), [17, 15, 13, 16, DESK.0]);
        assert_eq!(unfetched(&connection, at(0), None, 0)?, []);
        Ok(())
    }

    /// On thousands of items, the query walks the times from the newest, and
    /// looks each text up by its item: it sorts nothing, and never reads a
    /// table from end to end.
    #[test]
    fn a_large_library_is_searched_by_its_indexes() -> TestResult {
        let connection = library()?;
        connection.execute_batch(
            "WITH RECURSIVE numbers (n) AS (
                 SELECT 100 UNION ALL SELECT n + 1 FROM numbers WHERE n < 5099
             )
             INSERT INTO items (id, origin, residence, remote_id, url, archived, saved_at)
             SELECT n, 'instapaper', 'instapaper', 10000 + n, 'https://example.org/' || n,
                    n % 5 = 0, 1000000 + (n * 7919) % 5000
             FROM numbers;
             INSERT INTO content (item_id, state, markdown, plain_text, source, fetched_at)
             SELECT id, 'ready', 'Text', 'Text', 'instapaper', 0
             FROM items WHERE id >= 100 AND id % 100 <> 1;",
        )?;
        let mut items = Vec::new();
        let mut pages = Vec::new();
        for _ in 0..4 {
            let page = unfetched(&connection, at(0), items.last(), 20)?;
            pages.push(page.len());
            items.extend(page);
        }
        // Fifty of the new items, and the one of `library`.
        assert_eq!(pages, [20, 20, 11, 0]);
        assert!(items.is_sorted_by_key(|item| std::cmp::Reverse((item.saved_at, item.id))));

        // Without statistics, as the library opens, and with them.
        for prepare in ["", "ANALYZE"] {
            connection.execute_batch(prepare)?;
            let plan = plan(
                &connection,
                &query(),
                [0, i64::MAX, i64::MAX, 20, LONGEST_WAIT.as_secs()],
            )?;
            for step in [
                "SEARCH items USING INDEX items_by_saved_at",
                "SEARCH content USING COVERING INDEX content_items",
                "SEARCH fetches USING PRIMARY KEY (item_id=? AND kind=?)",
            ] {
                assert!(plan.contains(step), "{plan}");
            }
            assert!(!plan.contains("SCAN") && !plan.contains("TEMP"), "{plan}");
        }
        Ok(())
    }

    #[test]
    fn the_state_of_many_texts_comes_in_one_query_without_the_markdown() -> TestResult {
        let connection = library()?;
        connection.execute_batch(
            "UPDATE content SET words = 120 WHERE item_id = 2;
             INSERT INTO items (id, origin, residence, remote_id, url, title, saved_at)
             VALUES (3, 'url', 'local', NULL, 'https://example.org/chair', 'A chair', 3),
                    (4, 'url', 'local', NULL, 'https://example.org/stool', 'A stool', 4);
             INSERT INTO content (item_id, state, plain_text, words, source, fetched_at)
             VALUES (3, 'unavailable', '', NULL, 'local', 4);",
        )?;
        let states = stored(&connection, &[DESK, LAMP, ItemId(3), ItemId(4), GONE])?;
        assert_eq!(states.get(&LAMP), Some(&Stored::Ready { words: Some(120) }));
        assert_eq!(states.get(&ItemId(3)), Some(&Stored::Unavailable));
        // No text yet, and no such item: nothing to say.
        assert_eq!(states.get(&DESK), None);
        assert_eq!(states.get(&ItemId(4)), None);
        assert_eq!(states.get(&GONE), None);
        assert_eq!(states.len(), 2);
        assert!(stored(&connection, &[])?.is_empty());
        // A text whose words were not counted.
        connection.execute("UPDATE content SET words = NULL WHERE item_id = 2", [])?;
        assert_eq!(
            stored(&connection, &[LAMP])?.get(&LAMP),
            Some(&Stored::Ready { words: None })
        );
        Ok(())
    }

    #[test]
    fn a_long_list_of_items_is_one_parameter() -> TestResult {
        let connection = library()?;
        let many: Vec<ItemId> = (0..5_000).map(ItemId).collect();
        let states = stored(&connection, &many)?;
        assert_eq!(states.len(), 1);
        Ok(())
    }
}
