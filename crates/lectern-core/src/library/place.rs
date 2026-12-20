// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The place of reading in SQLite: the SQL of
//! [`ReaderDoor::reading_place`](crate::facade::ReaderDoor::reading_place),
//! [`save_reading_place`](crate::facade::ReaderDoor::save_reading_place) and
//! [`finish_reading`](crate::facade::ReaderDoor::finish_reading). Written by
//! TAR-094; the signatures are TAR-088's.
//!
//! **No column is new.** The place is `items.progress` and `items.progress_at`,
//! what was seen is `items.seen`, and finished is `seen = 1.0` with a place of
//! 1 (`plans/TAR-084.md`, question 7, and `plans/TAR-088.md`, "No migration",
//! which proves it on a library of the old schema).
//!
//! # What is written, and when
//!
//! The place goes to Instapaper, so it is written by
//! [`outbox::record_progress`], which keeps it, queues it and leaves one row
//! of progress for each article. That is done **only when the number that
//! goes there is not the one that is there**: what was seen is local, and a
//! change of it alone neither moves the time of the place (a later time would
//! win the next pull over a place that the phone sent meanwhile) nor sends
//! anything. A save of what the library holds is not a write at all.
//!
//! The rule of the end is [`ReadingPlace::as_saved`]: a save never finishes an
//! article, [`finish`] does, and sends a place of 1.

use jiff::Timestamp;
use rusqlite::{Connection, Transaction};

use super::items;
use super::types::{Item, ItemId, Progress};
use super::LibraryError;
use crate::reader::progress::ReadingPlace;
use crate::sync::outbox;

/// The place of `id`: `None` when it has no place and nothing was seen, an
/// article that was never opened.
pub fn get(connection: &Connection, id: ItemId) -> Result<Option<ReadingPlace>, LibraryError> {
    held(&items::get(connection, id)?)
}

/// Records `place` for `id`, as [`ReadingPlace::as_saved`] says, at `at`: the
/// time of the place, which the caller makes later than the one stored, so
/// that the newer write is the one that stays. In the transaction of the outbox's
/// step that sends it to Instapaper, as `record_progress` does.
pub fn save(
    transaction: &Transaction<'_>,
    id: ItemId,
    place: ReadingPlace,
    at: Timestamp,
) -> Result<(), LibraryError> {
    let item = items::get(transaction, id)?;
    let reading = place.as_saved(held(&item)?);
    write(transaction, &item, reading, at)
}

/// The reader got to the end of `id`: finished, a place of 1 to Instapaper.
pub fn finish(
    transaction: &Transaction<'_>,
    id: ItemId,
    at: Timestamp,
) -> Result<(), LibraryError> {
    let item = items::get(transaction, id)?;
    write(transaction, &item, ReadingPlace::FINISHED, at)
}

/// What the item holds, as the reader reads it. What was seen is never behind
/// the place (the triggers of the schema), and a place with nothing seen is a
/// place that was never opened.
fn held(item: &Item) -> Result<Option<ReadingPlace>, LibraryError> {
    if item.progress.is_none() && item.seen.is_none() {
        return Ok(None);
    }
    let place = item.progress.map_or(0.0, |progress| progress.percentage);
    let seen = item.seen.map_or(place, |seen| seen.max(place));
    ReadingPlace::new(place, seen)
        .map(Some)
        .ok_or(LibraryError::InvalidData)
}

fn write(
    transaction: &Transaction<'_>,
    item: &Item,
    reading: ReadingPlace,
    at: Timestamp,
) -> Result<(), LibraryError> {
    let there = item.progress.map_or(0.0, |progress| progress.percentage);
    let seen = held(item)?.map_or(0.0, ReadingPlace::seen);
    let sends = !reading.sent().total_cmp(&there).is_eq();
    if sends {
        let progress = Progress {
            percentage: reading.sent(),
            timestamp: at,
        };
        outbox::record_progress(transaction, item.id, progress, at)?;
    }
    // The place that was written takes what was seen along or lowers it, and
    // what the reader saw is put back.
    if sends || !reading.seen().total_cmp(&seen).is_eq() {
        items::set_seen(transaction, item.id, reading.seen())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::error::Error;

    use rusqlite::Connection;

    use super::*;
    use crate::instapaper::types::BookmarkId;
    use crate::library::items::NewItem;
    use crate::library::testing::{at, empty_library};
    use crate::library::types::{Origin, Residence};
    use crate::reader::progress::SEEN_CAP;

    type TestResult = Result<(), Box<dyn Error>>;

    /// The place, its time and what was seen, as the columns hold them.
    type Columns = (Option<f64>, Option<i64>, Option<f64>);

    fn reading(place: f64, seen: f64) -> ReadingPlace {
        ReadingPlace::new(place, seen).expect("a place")
    }

    /// An article on Instapaper, or one only here, never opened.
    fn article(connection: &Connection, residence: Residence) -> Result<ItemId, Box<dyn Error>> {
        let mut new = NewItem::new(Origin::Url, residence, at(10));
        new.url = Some("https://example.org/a".to_owned());
        if residence == Residence::Instapaper {
            new.remote_id = Some(BookmarkId(500));
        }
        Ok(items::upsert(connection, &new)?.0)
    }

    /// What the phone says of the article: a progress at a time, which the pull
    /// stores by the rule of the newer time.
    fn phone_says(connection: &Connection, place: f64, second: i64) -> TestResult {
        let mut new = NewItem::new(Origin::Url, Residence::Instapaper, at(10));
        new.url = Some("https://example.org/a".to_owned());
        new.remote_id = Some(BookmarkId(500));
        new.progress = Some(Progress {
            percentage: place,
            timestamp: at(second),
        });
        items::upsert(connection, &new)?;
        Ok(())
    }

    fn do_save(
        connection: &Connection,
        id: ItemId,
        place: ReadingPlace,
        second: i64,
    ) -> TestResult {
        let transaction = connection.unchecked_transaction()?;
        save(&transaction, id, place, at(second))?;
        Ok(transaction.commit()?)
    }

    fn do_finish(connection: &Connection, id: ItemId, second: i64) -> TestResult {
        let transaction = connection.unchecked_transaction()?;
        finish(&transaction, id, at(second))?;
        Ok(transaction.commit()?)
    }

    /// The queue, as it says what it asks.
    fn queue(connection: &Connection) -> Result<Vec<String>, Box<dyn Error>> {
        let mut statement = connection.prepare("SELECT action, data FROM outbox ORDER BY id")?;
        let rows = statement.query_map([], |row| {
            Ok(format!(
                "{} {}",
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?
            ))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// What goes to Instapaper: the place and the time, and nothing when
    /// nothing waits.
    fn sent(id: ItemId, place: f64, second: i64) -> String {
        format!(
            r#"progress {{"item":{},"progress":{{"percentage":{place:?},"timestamp":{second}}}}}"#,
            id.0
        )
    }

    /// The columns, as stored: the place, its time and what was seen.
    fn stored(connection: &Connection, id: ItemId) -> Result<Columns, Box<dyn Error>> {
        let item = items::get(connection, id)?;
        Ok((
            item.progress.map(|progress| progress.percentage),
            item.progress.map(|progress| progress.timestamp.as_second()),
            item.seen,
        ))
    }

    // --- get ----------------------------------------------------------------------

    #[test]
    fn an_article_never_opened_has_no_place_and_one_that_is_missing_is_not_found() -> TestResult {
        let connection = empty_library()?;
        let id = article(&connection, Residence::Instapaper)?;
        assert_eq!(get(&connection, id), Ok(None));
        assert_eq!(get(&connection, ItemId(404)), Err(LibraryError::NotFound));
        Ok(())
    }

    #[test]
    fn the_place_comes_with_what_was_seen_and_finished_is_a_seen_of_1() -> TestResult {
        let connection = empty_library()?;
        let id = article(&connection, Residence::Local)?;
        // Seen without a place: the start.
        items::set_seen(&connection, id, 0.2)?;
        assert_eq!(get(&connection, id), Ok(Some(reading(0.0, 0.2))));
        let progress = |percentage| Progress {
            percentage,
            timestamp: at(50),
        };
        items::set_progress(&connection, id, progress(0.3))?;
        items::set_seen(&connection, id, 0.55)?;
        assert_eq!(get(&connection, id), Ok(Some(reading(0.3, 0.55))));
        assert!(!reading(0.3, 0.55).finished());
        items::set_progress(&connection, id, progress(1.0))?;
        let held = get(&connection, id)?.expect("a place");
        assert_eq!(held, ReadingPlace::FINISHED);
        assert!(held.finished());
        Ok(())
    }

    #[test]
    fn a_place_that_came_from_the_phone_brings_what_was_seen_with_it() -> TestResult {
        let connection = empty_library()?;
        let id = article(&connection, Residence::Instapaper)?;
        phone_says(&connection, 0.4, 100)?;
        assert_eq!(get(&connection, id), Ok(Some(reading(0.4, 0.4))));
        Ok(())
    }

    // --- save: what is written ----------------------------------------------------

    #[test]
    fn a_place_is_written_with_its_time_and_what_was_seen_and_goes_to_the_queue() -> TestResult {
        let connection = empty_library()?;
        let id = article(&connection, Residence::Instapaper)?;
        do_save(&connection, id, reading(0.3, 0.35), 100)?;
        assert_eq!(stored(&connection, id)?, (Some(0.3), Some(100), Some(0.35)));
        assert_eq!(get(&connection, id), Ok(Some(reading(0.3, 0.35))));
        assert_eq!(queue(&connection)?, [sent(id, 0.3, 100)]);
        Ok(())
    }

    #[test]
    fn the_last_place_is_the_only_row_of_progress_of_the_article() -> TestResult {
        let connection = empty_library()?;
        let id = article(&connection, Residence::Instapaper)?;
        for (step, second) in [(1.0, 100), (2.0, 101), (3.0, 102)] {
            do_save(&connection, id, reading(step / 10.0, step / 10.0), second)?;
        }
        assert_eq!(queue(&connection)?, [sent(id, 0.3, 102)]);
        Ok(())
    }

    #[test]
    fn going_back_in_the_text_lowers_the_place_and_what_was_seen_and_sends_the_lower_place(
    ) -> TestResult {
        let connection = empty_library()?;
        let id = article(&connection, Residence::Instapaper)?;
        do_save(&connection, id, reading(0.6, 0.7), 100)?;
        do_save(&connection, id, reading(0.2, 0.3), 101)?;
        assert_eq!(stored(&connection, id)?, (Some(0.2), Some(101), Some(0.3)));
        assert_eq!(queue(&connection)?, [sent(id, 0.2, 101)]);
        Ok(())
    }

    #[test]
    fn an_article_that_is_only_here_keeps_the_place_and_queues_nothing() -> TestResult {
        let connection = empty_library()?;
        let id = article(&connection, Residence::Local)?;
        do_save(&connection, id, reading(0.3, 0.35), 100)?;
        assert_eq!(stored(&connection, id)?, (Some(0.3), Some(100), Some(0.35)));
        assert_eq!(queue(&connection)?, Vec::<String>::new());
        Ok(())
    }

    #[test]
    fn a_missing_article_is_not_found_and_nothing_is_written() -> TestResult {
        let connection = empty_library()?;
        let transaction = connection.unchecked_transaction()?;
        assert_eq!(
            save(&transaction, ItemId(404), reading(0.3, 0.35), at(100)),
            Err(LibraryError::NotFound)
        );
        assert_eq!(
            finish(&transaction, ItemId(404), at(100)),
            Err(LibraryError::NotFound)
        );
        Ok(())
    }

    // --- save: what is not written ---------------------------------------------------

    #[test]
    fn what_the_library_holds_already_is_not_written_again_nor_sent_again() -> TestResult {
        let connection = empty_library()?;
        let id = article(&connection, Residence::Instapaper)?;
        do_save(&connection, id, reading(0.3, 0.35), 100)?;
        do_save(&connection, id, reading(0.3, 0.35), 200)?;
        assert_eq!(stored(&connection, id)?, (Some(0.3), Some(100), Some(0.35)));
        assert_eq!(queue(&connection)?, [sent(id, 0.3, 100)]);
        Ok(())
    }

    #[test]
    fn what_was_seen_alone_is_local_it_keeps_the_time_of_the_place_and_sends_nothing() -> TestResult
    {
        let connection = empty_library()?;
        let id = article(&connection, Residence::Instapaper)?;
        do_save(&connection, id, reading(0.3, 0.35), 100)?;
        do_save(&connection, id, reading(0.3, 0.6), 200)?;
        assert_eq!(stored(&connection, id)?, (Some(0.3), Some(100), Some(0.6)));
        // And lower, back to the place.
        do_save(&connection, id, reading(0.3, 0.3), 300)?;
        assert_eq!(stored(&connection, id)?, (Some(0.3), Some(100), Some(0.3)));
        assert_eq!(queue(&connection)?, [sent(id, 0.3, 100)]);
        Ok(())
    }

    #[test]
    fn the_start_of_an_article_never_opened_is_not_a_place_to_send() -> TestResult {
        let connection = empty_library()?;
        let id = article(&connection, Residence::Instapaper)?;
        do_save(&connection, id, reading(0.0, 0.0), 100)?;
        assert_eq!(stored(&connection, id)?, (None, None, None));
        assert_eq!(queue(&connection)?, Vec::<String>::new());
        // The first lines seen are what was seen: local, and not sent.
        do_save(&connection, id, reading(0.0, 0.08), 101)?;
        assert_eq!(stored(&connection, id)?, (None, None, Some(0.08)));
        assert_eq!(get(&connection, id), Ok(Some(reading(0.0, 0.08))));
        assert_eq!(queue(&connection)?, Vec::<String>::new());
        Ok(())
    }

    // --- The end ------------------------------------------------------------------------

    #[test]
    fn a_save_never_finishes_it_stops_at_99_percent_and_sends_the_place() -> TestResult {
        let connection = empty_library()?;
        let id = article(&connection, Residence::Instapaper)?;
        do_save(&connection, id, reading(0.9, 1.0), 100)?;
        assert_eq!(
            stored(&connection, id)?,
            (Some(0.9), Some(100), Some(SEEN_CAP))
        );
        assert_eq!(queue(&connection)?, [sent(id, 0.9, 100)]);
        // Not even a place of 1 with all of it seen.
        do_save(&connection, id, ReadingPlace::FINISHED, 101)?;
        assert_eq!(
            stored(&connection, id)?,
            (Some(SEEN_CAP), Some(101), Some(SEEN_CAP))
        );
        assert_eq!(queue(&connection)?, [sent(id, SEEN_CAP, 101)]);
        assert!(!get(&connection, id)?.expect("a place").finished());
        Ok(())
    }

    #[test]
    fn finishing_sends_a_place_of_1_and_what_was_seen_is_all_of_it() -> TestResult {
        let connection = empty_library()?;
        let id = article(&connection, Residence::Instapaper)?;
        do_save(&connection, id, reading(0.9, SEEN_CAP), 100)?;
        do_finish(&connection, id, 110)?;
        assert_eq!(stored(&connection, id)?, (Some(1.0), Some(110), Some(1.0)));
        assert_eq!(get(&connection, id), Ok(Some(ReadingPlace::FINISHED)));
        assert_eq!(queue(&connection)?, [sent(id, 1.0, 110)]);
        // An article that is finished is not finished again.
        do_finish(&connection, id, 120)?;
        assert_eq!(stored(&connection, id)?, (Some(1.0), Some(110), Some(1.0)));
        assert_eq!(queue(&connection)?, [sent(id, 1.0, 110)]);
        Ok(())
    }

    #[test]
    fn an_article_never_opened_can_be_finished_and_one_only_here_keeps_it_here() -> TestResult {
        let connection = empty_library()?;
        let there = article(&connection, Residence::Instapaper)?;
        do_finish(&connection, there, 100)?;
        assert_eq!(
            stored(&connection, there)?,
            (Some(1.0), Some(100), Some(1.0))
        );
        assert_eq!(queue(&connection)?, [sent(there, 1.0, 100)]);
        let connection = empty_library()?;
        let here = article(&connection, Residence::Local)?;
        do_finish(&connection, here, 100)?;
        assert_eq!(
            stored(&connection, here)?,
            (Some(1.0), Some(100), Some(1.0))
        );
        assert_eq!(queue(&connection)?, Vec::<String>::new());
        Ok(())
    }

    #[test]
    fn a_place_saved_late_after_the_end_does_not_undo_it_while_it_is_still_at_its_end() -> TestResult
    {
        let connection = empty_library()?;
        let id = article(&connection, Residence::Instapaper)?;
        do_finish(&connection, id, 100)?;
        let rows = queue(&connection)?;
        for late in [
            reading(0.92, SEEN_CAP),
            reading(0.97, 1.0),
            reading(0.4, 1.0),
            ReadingPlace::FINISHED,
        ] {
            do_save(&connection, id, late, 200)?;
            assert_eq!(
                stored(&connection, id)?,
                (Some(1.0), Some(100), Some(1.0)),
                "{late:?}"
            );
            assert_eq!(queue(&connection)?, rows, "{late:?}");
        }
        Ok(())
    }

    #[test]
    fn going_back_into_the_text_after_the_end_lowers_it_and_sends_the_lower_place() -> TestResult {
        let connection = empty_library()?;
        let id = article(&connection, Residence::Instapaper)?;
        do_finish(&connection, id, 100)?;
        do_save(&connection, id, reading(0.5, 0.6), 200)?;
        assert_eq!(stored(&connection, id)?, (Some(0.5), Some(200), Some(0.6)));
        assert!(!get(&connection, id)?.expect("a place").finished());
        assert_eq!(queue(&connection)?, [sent(id, 0.5, 200)]);
        // The end comes back and goes: the cap again, and finished only by the end.
        do_save(&connection, id, reading(0.9, 1.0), 300)?;
        assert_eq!(
            stored(&connection, id)?,
            (Some(0.9), Some(300), Some(SEEN_CAP))
        );
        Ok(())
    }

    #[test]
    fn marking_as_unread_sends_a_progress_of_0_and_ends_finished() -> TestResult {
        let connection = empty_library()?;
        let id = article(&connection, Residence::Instapaper)?;
        do_finish(&connection, id, 100)?;
        do_save(&connection, id, ReadingPlace::UNREAD, 200)?;
        assert_eq!(stored(&connection, id)?, (Some(0.0), Some(200), Some(0.0)));
        assert_eq!(queue(&connection)?, [sent(id, 0.0, 200)]);
        assert_eq!(get(&connection, id), Ok(Some(ReadingPlace::UNREAD)));
        Ok(())
    }

    // --- What the phone says --------------------------------------------------------------

    #[test]
    fn a_place_of_the_phone_with_the_same_time_does_not_take_the_one_saved_here() -> TestResult {
        let connection = empty_library()?;
        let id = article(&connection, Residence::Instapaper)?;
        do_save(&connection, id, reading(0.5, 0.6), 100)?;
        phone_says(&connection, 0.2, 100)?;
        assert_eq!(stored(&connection, id)?, (Some(0.5), Some(100), Some(0.6)));
        // Older, the same.
        phone_says(&connection, 0.2, 99)?;
        assert_eq!(stored(&connection, id)?, (Some(0.5), Some(100), Some(0.6)));
        Ok(())
    }

    #[test]
    fn a_newer_place_of_the_phone_wins_and_takes_what_was_seen_as_far_as_it_goes() -> TestResult {
        let connection = empty_library()?;
        let id = article(&connection, Residence::Instapaper)?;
        do_save(&connection, id, reading(0.5, 0.6), 100)?;
        phone_says(&connection, 0.9, 101)?;
        assert_eq!(get(&connection, id), Ok(Some(reading(0.9, 0.9))));
        // A newer place that is behind leaves what was seen where it was.
        phone_says(&connection, 0.2, 102)?;
        assert_eq!(get(&connection, id), Ok(Some(reading(0.2, 0.9))));
        Ok(())
    }

    #[test]
    fn an_article_finished_here_and_begun_again_on_the_phone_is_not_finished() -> TestResult {
        let connection = empty_library()?;
        let id = article(&connection, Residence::Instapaper)?;
        do_finish(&connection, id, 100)?;
        // The phone, before: finished stays.
        phone_says(&connection, 0.1, 99)?;
        assert_eq!(get(&connection, id), Ok(Some(ReadingPlace::FINISHED)));
        // The phone, after: begun again, and what was seen goes down with it.
        phone_says(&connection, 0.1, 101)?;
        assert_eq!(get(&connection, id), Ok(Some(reading(0.1, 0.1))));
        Ok(())
    }

    #[test]
    fn a_save_after_a_place_from_the_phone_is_ours_and_is_later_when_the_caller_makes_it_so(
    ) -> TestResult {
        let connection = empty_library()?;
        let id = article(&connection, Residence::Instapaper)?;
        phone_says(&connection, 0.8, 1000)?;
        do_save(&connection, id, reading(0.31, 0.41), 1001)?;
        // What the reader sees here is what was seen, whatever the phone saw.
        assert_eq!(
            stored(&connection, id)?,
            (Some(0.31), Some(1001), Some(0.41))
        );
        assert_eq!(queue(&connection)?, [sent(id, 0.31, 1001)]);
        Ok(())
    }
}
