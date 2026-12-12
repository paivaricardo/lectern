// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The images of the articles: which ones are still to be downloaded, for the
//! prefetch (TAR-059), and every address that the library cites, for the
//! cleaning of the cache of images. Written by TAR-054.
//!
//! The images themselves are files of `content/images.rs` (TAR-042); here are
//! only their addresses: the cover of each item, and the images of its text.
//!
//! Each function takes the connection that a closure of
//! [`Library::call`](super::connection::Library::call) has, and writes with a
//! single statement.

use std::collections::HashSet;

use jiff::Timestamp;
use rusqlite::{params, Connection, OptionalExtension, Row};

use super::content::{Images, KEPT_OFFLINE, LONGEST_WAIT};
use super::types::{Instant, ItemId};
use super::LibraryError;

/// An item with images still to be downloaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unfetched {
    pub id: ItemId,
    /// With the id, its place in the order.
    pub saved_at: Timestamp,
    /// Every image of the item, downloaded before or not: the cover, then
    /// those of the text in its order, each one once. With none left, as when
    /// the text was deleted, the item only needs [`fetched`].
    pub addresses: Vec<String>,
    /// How many attempts failed ([`postpone`]).
    pub attempts: u32,
}

/// The items with images to be downloaded that fit `filter`. The `CROSS JOIN`
/// keeps SQLite to the order of the items, from the one given: beginning with
/// `fetches`, each page of a first sync would read and sort them all.
fn select(filter: &str) -> String {
    format!(
        "SELECT items.id, items.saved_at, items.image_url, content.images, fetches.attempts
         FROM items
         CROSS JOIN fetches ON fetches.item_id = items.id AND fetches.kind = 'images'
         LEFT JOIN content ON content.item_id = items.id
         WHERE {filter}"
    )
}

/// The item in a row of [`select`].
fn from_row(row: &Row<'_>) -> rusqlite::Result<Unfetched> {
    Ok(Unfetched {
        id: row.get(0)?,
        saved_at: row.get::<_, Instant>(1)?.0,
        addresses: addresses(row.get(2)?, row.get(3)?),
        attempts: row.get(4)?,
    })
}

/// The query of [`unfetched`].
fn query() -> String {
    select(&format!(
        "{KEPT_OFFLINE}
           AND (fetches.not_before IS NULL OR fetches.not_before <= ?1
                OR fetches.not_before > ?1 + ?5)
           AND (items.saved_at, items.id) < (?2, ?3)
         ORDER BY items.saved_at DESC, items.id DESC
         LIMIT ?4"
    ))
}

/// The items with images to download now, so that they can be read offline:
/// the newest first, at most `limit` of them, after the one given. They are
/// the same as those of
/// [`content::unfetched`](super::content::unfetched) (DEC-055).
///
/// An item comes in when it gets a cover, or another one, and when a text with
/// images is stored, even the same text again. It stays until [`fetched`]
/// says that its images are all there, or that they cannot be had, and is left
/// out until the time that [`postpone`] gives, unless that is more than
/// [`LONGEST_WAIT`] after `now`, which only a wrong clock can have written.
/// One in the Archive is not here, but it is when it goes to Favorites or
/// leaves the Archive.
///
/// Like the texts, a cycle goes through the pages with `after`.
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
        from_row,
    )?;
    Ok(items.collect::<rusqlite::Result<_>>()?)
}

/// The images of the item `id` to download, when it has some, such as those of
/// an archived item that the user opens: wherever the item is, and even if
/// [`postpone`] left it for later.
pub fn of_item(connection: &Connection, id: ItemId) -> Result<Option<Unfetched>, LibraryError> {
    Ok(connection
        .query_row(&select("items.id = ?1"), [id], from_row)
        .optional()?)
}

/// The images of an item: its cover, then those of its text, each one once.
fn addresses(cover: Option<String>, text: Option<Images>) -> Vec<String> {
    let mut addresses = Vec::from_iter(cover);
    addresses.extend(text.into_iter().flat_map(|Images(images)| images));
    let mut seen = HashSet::new();
    addresses.retain(|address| seen.insert(address.clone()));
    addresses
}

/// Makes the images of every item pending again: the cover of each one that
/// has a cover, and the images of each text that cites some, whatever was
/// downloaded or tried before, with no attempt and no wait.
///
/// The library takes an item's images as downloaded once [`fetched`] says so,
/// and keeps no row for them, so it cannot see that the files are gone. When
/// the caller finds that the cache of images was lost (the user deleted its
/// folder, or the library came from another machine), this brings the images
/// back, as the only other thing that makes them pending again is a new cover
/// or a new text.
///
/// Call it once per loss, and not once per cycle that finds the folder missing:
/// the folder only comes back with the first image downloaded, so a cycle in
/// which every download fails would call it again and again, and each call
/// gives back the attempts and the waits, and brings what was given up. The
/// caller calls it before any download of the session, with none in flight,
/// since a download that began before it and ends after it would find the
/// same addresses and have [`fetched`] delete the row just made; and before an
/// open article downloads an image, which makes the folder exist and hides the
/// loss. It records that the loss was handled, for example by creating the
/// folder with a marker right after, so that the next session does not see
/// the same loss again.
///
/// One statement, so it is whole or not at all. An item in the Archive is made
/// pending too, and [`unfetched`] leaves it out as always until it goes to
/// Favorites or leaves the Archive; [`of_item`] gives it when it opens.
pub fn refetch_all(connection: &Connection) -> Result<(), LibraryError> {
    connection.execute(
        "INSERT INTO fetches (item_id, kind)
         SELECT items.id, 'images' FROM items
         WHERE items.image_url IS NOT NULL
            OR EXISTS (
                SELECT 1 FROM content
                WHERE content.item_id = items.id AND content.images <> '[]'
            )
         ON CONFLICT DO UPDATE SET attempts = 0, not_before = NULL",
        [],
    )?;
    Ok(())
}

/// Records that there is nothing left to download of `item`, as [`unfetched`]
/// or [`of_item`] gave it: its images are all in the cache, or the ones that
/// are not cannot be had.
///
/// If the cover or the text changed meanwhile, the item stays as it is, to
/// have its new images downloaded. This does nothing to an item that is no
/// longer in the library.
pub fn fetched(connection: &Connection, item: &Unfetched) -> Result<(), LibraryError> {
    if still_has(connection, item)? {
        connection.execute(
            "DELETE FROM fetches WHERE item_id = ?1 AND kind = 'images'",
            [item.id],
        )?;
    }
    Ok(())
}

/// Records that an attempt at the images of `item`, as [`unfetched`] or
/// [`of_item`] gave it, failed, and leaves the item out of [`unfetched`] until
/// `not_before`. How long to wait is the caller's to say, but never more than
/// [`LONGEST_WAIT`] from now.
///
/// Like [`fetched`], this does nothing if the cover or the text changed
/// meanwhile: the new images were not tried yet.
pub fn postpone(
    connection: &Connection,
    item: &Unfetched,
    not_before: Timestamp,
) -> Result<(), LibraryError> {
    if still_has(connection, item)? {
        connection.execute(
            "UPDATE fetches SET attempts = attempts + 1, not_before = ?2
             WHERE item_id = ?1 AND kind = 'images'",
            params![item.id, Instant(not_before)],
        )?;
    }
    Ok(())
}

/// Whether the images of `item` are still the ones it was given with.
fn still_has(connection: &Connection, item: &Unfetched) -> Result<bool, LibraryError> {
    let stored = of_item(connection, item.id)?;
    Ok(stored.is_some_and(|stored| stored.addresses == item.addresses))
}

/// The address of every image that the library cites, each one once, in no
/// order: the covers and the images of the texts, of every item, archived or
/// not. These are the images to keep when the cache is cleaned.
///
/// A row that cannot be read is an error, and never a shorter list: the
/// cleaning removes what the list does not have.
pub fn cited(connection: &Connection) -> Result<Vec<String>, LibraryError> {
    let mut cited = HashSet::new();
    let mut covers =
        connection.prepare_cached("SELECT image_url FROM items WHERE image_url IS NOT NULL")?;
    for cover in covers.query_map([], |row| row.get::<_, String>(0))? {
        cited.insert(cover?);
    }
    let mut texts = connection.prepare_cached("SELECT images FROM content")?;
    for images in texts.query_map([], |row| row.get(0))? {
        let Images(images) = images?;
        cited.extend(images);
    }
    Ok(cited.into_iter().collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::instapaper::types::BookmarkId;
    use crate::library::content;
    use crate::library::items::{self, Details, NewItem};
    use crate::library::testing::{at, empty_library, plan};
    use crate::library::types::{Content, ContentSource, FolderId, Origin, Residence};

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    const COVER: &str = "https://cdn.example.org/cover.jpg";
    const OTHER_COVER: &str = "https://cdn.example.org/another.jpg";
    const DESK: &str = "https://cdn.example.org/desk.png";
    const LAMP: &str = "https://cdn.example.org/a lamp.png";

    /// The folder of [`library`].
    const FOLDER: FolderId = FolderId(1);

    /// A library with a folder.
    fn library() -> Result<Connection, Box<dyn std::error::Error>> {
        let connection = empty_library()?;
        connection.execute_batch(
            "INSERT INTO folders (id, residence, title, position)
             VALUES (1, 'instapaper', 'Someday', 1)",
        )?;
        Ok(connection)
    }

    /// A bookmark in Inbox, with or without a cover.
    fn bookmark(remote_id: i64, cover: Option<&str>) -> NewItem {
        NewItem {
            remote_id: Some(BookmarkId(remote_id)),
            url: Some("https://example.org/".to_owned()),
            image_url: cover.map(str::to_owned),
            ..NewItem::new(Origin::Instapaper, Residence::Instapaper, at(remote_id))
        }
    }

    fn put(connection: &Connection, item: &NewItem) -> Result<ItemId, LibraryError> {
        items::upsert(connection, item).map(|(id, _)| id)
    }

    /// A text that cites `images`.
    fn text(plain_text: &str, images: &[&str]) -> Content {
        Content {
            markdown: plain_text.to_owned(),
            plain_text: plain_text.to_owned(),
            words: None,
            paywalled: false,
            direction: None,
            language: None,
            images: images.iter().map(|&image| image.to_owned()).collect(),
            source: ContentSource::Instapaper,
            fetched_at: at(0),
        }
    }

    /// All that is to be downloaded at `second`.
    fn pending(connection: &Connection, second: i64) -> Result<Vec<Unfetched>, LibraryError> {
        unfetched(connection, at(second), None, 100)
    }

    /// The only item to be downloaded at `second`.
    fn only(connection: &Connection, second: i64) -> Result<Unfetched, Box<dyn std::error::Error>> {
        let [item] = <[_; 1]>::try_from(pending(connection, second)?)
            .map_err(|items| format!("not one item: {items:?}"))?;
        Ok(item)
    }

    // --- What is to be downloaded ---------------------------------------------

    #[test]
    fn the_cover_comes_before_the_images_of_the_text_each_once() -> TestResult {
        for (cover, images, expected) in [
            (None, None, None),
            (None, Some(vec![]), None),
            (Some(COVER), None, Some(vec![COVER])),
            (Some(COVER), Some(vec![]), Some(vec![COVER])),
            (None, Some(vec![LAMP, DESK, LAMP]), Some(vec![LAMP, DESK])),
            (
                Some(COVER),
                Some(vec![LAMP, COVER, DESK]),
                Some(vec![COVER, LAMP, DESK]),
            ),
        ] {
            let connection = library()?;
            let id = put(&connection, &bookmark(7, cover))?;
            if let Some(images) = images {
                content::store(&connection, id, &text("Oak", &images))?;
            }
            let expected = expected.map(|addresses| Unfetched {
                id,
                saved_at: at(7),
                addresses: addresses.into_iter().map(str::to_owned).collect(),
                attempts: 0,
            });
            assert_eq!(pending(&connection, 0)?, Vec::from_iter(expected));
        }
        Ok(())
    }

    #[test]
    fn only_another_cover_is_downloaded_again() -> TestResult {
        let connection = library()?;
        let id = put(&connection, &bookmark(7, Some(COVER)))?;
        let other = put(&connection, &bookmark(8, None))?;
        fetched(&connection, &only(&connection, 0)?)?;
        assert_eq!(pending(&connection, 0)?, []);

        // What each cycle of the pull brings, and an edited title.
        let title = Some("A desk".to_owned());
        for item in [
            bookmark(7, Some(COVER)),
            bookmark(7, None),
            NewItem {
                title: title.clone(),
                ..bookmark(7, Some(COVER))
            },
        ] {
            put(&connection, &item)?;
            assert_eq!(pending(&connection, 0)?, []);
        }
        for image_url in [None, Some(COVER.to_owned())] {
            let details = Details {
                title: title.clone(),
                image_url,
                ..Details::default()
            };
            items::set_details(&connection, id, &details)?;
            assert_eq!(pending(&connection, 0)?, []);
        }

        // A first cover, or another one, is downloaded at once, even if the
        // one before waited.
        let details = |cover: &str| Details {
            image_url: Some(cover.to_owned()),
            ..Details::default()
        };
        put(&connection, &bookmark(7, Some(OTHER_COVER)))?;
        let item = only(&connection, 0)?;
        assert_eq!((item.id, item.attempts), (id, 0));
        assert_eq!(item.addresses, [OTHER_COVER]);
        postpone(&connection, &item, at(100))?;
        assert_eq!(pending(&connection, 0)?, []);
        items::set_details(&connection, id, &details(COVER))?;
        let item = only(&connection, 0)?;
        assert_eq!(item.addresses, [COVER]);
        assert_eq!(item.attempts, 0);
        fetched(&connection, &item)?;
        items::set_details(&connection, other, &details(COVER))?;
        assert_eq!(only(&connection, 0)?.id, other);
        Ok(())
    }

    /// The same text too: the user asked for it again.
    #[test]
    fn a_text_stored_again_has_its_images_checked_again() -> TestResult {
        let connection = library()?;
        let id = put(&connection, &bookmark(7, None))?;
        let store = |plain_text, images: &[&str]| {
            content::store(&connection, id, &text(plain_text, images))
        };
        store("Oak", &[DESK])?;
        for (plain_text, images) in [("Oak", [DESK]), ("Ash", [DESK]), ("Ash", [LAMP])] {
            fetched(&connection, &only(&connection, 0)?)?;
            assert_eq!(pending(&connection, 0)?, []);
            store(plain_text, &images)?;
            postpone(&connection, &only(&connection, 0)?, at(100))?;
            assert_eq!(pending(&connection, 0)?, []);
            store(plain_text, &images)?;
            let item = only(&connection, 0)?;
            assert_eq!(item.addresses, images);
            assert_eq!(item.attempts, 0);
        }

        // A text with no images leaves nothing to do, and neither does one
        // that is deleted: what was pending has nothing left to download.
        for id in [id, put(&connection, &bookmark(8, None))?] {
            fetched(&connection, &only(&connection, 0)?)?;
            content::store(&connection, id, &text("Elm", &[]))?;
            assert_eq!(pending(&connection, 0)?, []);
            content::store(&connection, id, &text("Elm", &[DESK]))?;
            content::delete(&connection, id)?;
            assert_eq!(only(&connection, 0)?.addresses, Vec::<String>::new());
        }
        Ok(())
    }

    #[test]
    fn a_failed_attempt_waits_for_its_time() -> TestResult {
        let connection = library()?;
        let id = put(&connection, &bookmark(7, Some(COVER)))?;
        let other = put(&connection, &bookmark(8, Some(COVER)))?;
        let failing = || -> Result<Unfetched, Box<dyn std::error::Error>> {
            let items = pending(&connection, i64::from(u32::MAX))?;
            Ok(items.into_iter().find(|item| item.id == id).ok_or("gone")?)
        };
        // The last wait is shorter than the one before it.
        for (attempt, time) in (1..).zip([100, 1_000, 500]) {
            postpone(&connection, &failing()?, at(time))?;
            for (now, expected) in [(time - 1, vec![other]), (time, vec![other, id])] {
                let ids = Vec::from_iter(pending(&connection, now)?.iter().map(|item| item.id));
                assert_eq!(ids, expected, "attempt {attempt}, at {now}");
            }
            assert_eq!(failing()?.attempts, attempt);
        }
        fetched(&connection, &failing()?)?;
        assert_eq!(only(&connection, i64::from(u32::MAX))?.id, other);
        Ok(())
    }

    /// A clock that was far ahead wrote a wait of years; once it is right, the
    /// images are not left out for them.
    #[test]
    fn a_wait_longer_than_any_the_caller_gives_is_a_wrong_clock() -> TestResult {
        let connection = library()?;
        let id = put(&connection, &bookmark(7, Some(COVER)))?;
        let longest = content::LONGEST_WAIT.as_secs();
        for (not_before, now, due) in [
            (longest, 0, false),
            (longest + 1, 0, true),
            (1_000 + longest, 1_000, false),
            (1_000 + longest + 1, 1_000, true),
            (50 * 365 * 24 * 3_600, 1_000, true),
            (500, 1_000, true),
        ] {
            postpone(&connection, &only_of(&connection, id)?, at(not_before))?;
            assert_eq!(
                pending(&connection, now)?.is_empty(),
                !due,
                "waiting until {not_before}, at {now}"
            );
        }
        Ok(())
    }

    /// The cache folder is deleted: the library cannot tell, as "downloaded"
    /// is the lack of a row.
    #[test]
    fn every_image_is_to_be_downloaded_again_when_the_cache_is_lost() -> TestResult {
        let connection = library()?;
        let cover = put(&connection, &bookmark(7, Some(COVER)))?;
        let both = put(&connection, &bookmark(8, Some(OTHER_COVER)))?;
        content::store(&connection, both, &text("Oak", &[DESK]))?;
        let only_text = put(&connection, &bookmark(9, None))?;
        content::store(&connection, only_text, &text("Ash", &[LAMP]))?;
        let none = put(&connection, &bookmark(10, None))?;
        content::store(&connection, none, &text("Elm", &[]))?;
        let nothing = put(&connection, &bookmark(11, None))?;
        let archived = put(
            &connection,
            &NewItem {
                archived: true,
                ..bookmark(12, Some(COVER))
            },
        )?;

        // Everything is downloaded, one that failed before included.
        postpone(&connection, &only_of(&connection, only_text)?, at(500))?;
        for id in [cover, both, only_text, archived] {
            fetched(&connection, &only_of(&connection, id)?)?;
        }
        assert_eq!(pending(&connection, 100_000_000_000)?, []);
        assert_eq!(of_item(&connection, cover)?, None);

        // One that failed and waits is tried at once, with no attempt behind.
        let waiting = put(&connection, &bookmark(13, Some(COVER)))?;
        postpone(&connection, &only_of(&connection, waiting)?, at(1_000))?;
        assert_eq!(pending(&connection, 0)?, []);
        assert_eq!(only_of(&connection, waiting)?.attempts, 1);

        refetch_all(&connection)?;
        let items = pending(&connection, 0)?;
        let found = Vec::from_iter(items.iter().map(|item| (item.id, item.attempts)));
        assert_eq!(found, [(waiting, 0), (only_text, 0), (both, 0), (cover, 0)]);
        assert_eq!(items[1].addresses, [LAMP]);
        assert_eq!(items[2].addresses, [OTHER_COVER, DESK]);
        // Those with nothing to download stay without, and the Archive waits.
        for id in [none, nothing] {
            assert_eq!(of_item(&connection, id)?, None);
        }
        assert_eq!(
            of_item(&connection, archived)?.map(|item| item.addresses),
            Some(vec![COVER.to_owned()])
        );

        // Once more it changes nothing, and what was downloaded again is done.
        refetch_all(&connection)?;
        assert_eq!(pending(&connection, 0)?, items);
        for item in &items {
            fetched(&connection, item)?;
        }
        assert_eq!(pending(&connection, 0)?, []);
        Ok(())
    }

    #[test]
    fn the_text_and_the_images_wait_each_for_its_own_time() -> TestResult {
        let connection = library()?;
        let bare = put(&connection, &bookmark(6, None))?;
        let id = put(&connection, &bookmark(7, Some(COVER)))?;
        let texts = |second| -> Result<Vec<_>, LibraryError> {
            let items = content::unfetched(&connection, at(second), None, 100)?;
            Ok(Vec::from_iter(
                items.iter().map(|item| (item.id, item.attempts)),
            ))
        };
        for id in [bare, id] {
            content::postpone(&connection, id, at(100))?;
        }
        assert_eq!(texts(99)?, []);
        let item = only(&connection, 0)?;
        assert_eq!((item.id, item.attempts), (id, 0));

        postpone(&connection, &item, at(200))?;
        assert_eq!(texts(99)?, []);
        assert_eq!(texts(100)?, [(id, 1), (bare, 1)]);
        assert_eq!(pending(&connection, 199)?, []);
        fetched(&connection, &only(&connection, 200)?)?;
        assert_eq!(texts(99)?, []);
        assert_eq!(texts(100)?, [(id, 1), (bare, 1)]);

        // The images of a text that comes while the cover waits were not tried.
        put(&connection, &bookmark(7, Some(OTHER_COVER)))?;
        postpone(&connection, &only(&connection, 0)?, at(200))?;
        content::store(&connection, id, &text("Oak", &[DESK]))?;
        let item = only(&connection, 0)?;
        assert_eq!(item.addresses, [OTHER_COVER, DESK]);
        assert_eq!(item.attempts, 0);
        Ok(())
    }

    /// A download takes seconds, and the library goes on.
    #[test]
    fn what_changed_during_the_download_is_still_to_be_downloaded() -> TestResult {
        type Change = fn(&Connection, ItemId) -> Result<(), LibraryError>;
        let changes: [(Change, &[&str]); 3] = [
            (
                |connection, _| put(connection, &bookmark(7, Some(OTHER_COVER))).map(drop),
                &[OTHER_COVER, DESK],
            ),
            (
                |connection, id| content::store(connection, id, &text("Ash", &[LAMP])),
                &[COVER, LAMP],
            ),
            (
                |connection, id| content::store(connection, id, &text("Ash", &[DESK, LAMP])),
                &[COVER, DESK, LAMP],
            ),
        ];
        for (change, expected) in changes {
            for failed in [false, true] {
                let connection = library()?;
                let id = put(&connection, &bookmark(7, Some(COVER)))?;
                content::store(&connection, id, &text("Oak", &[DESK]))?;
                let before = only(&connection, 0)?;
                let finish = |item: &Unfetched| {
                    if failed {
                        postpone(&connection, item, at(100))
                    } else {
                        fetched(&connection, item)
                    }
                };

                change(&connection, id)?;
                finish(&before)?;
                let item = only(&connection, 0)?;
                assert_eq!(item.addresses, expected);
                assert_eq!(item.attempts, 0);
                finish(&item)?;
                assert_eq!(pending(&connection, 0)?, []);
                assert_eq!(pending(&connection, 100)?.len(), usize::from(failed));
            }
        }
        Ok(())
    }

    #[test]
    fn an_item_that_is_gone_takes_its_images_with_it() -> TestResult {
        let connection = library()?;
        let id = put(&connection, &bookmark(7, Some(COVER)))?;
        content::store(&connection, id, &text("Oak", &[DESK]))?;
        let item = only(&connection, 0)?;
        items::delete(&connection, id)?;
        fetched(&connection, &item)?;
        postpone(&connection, &item, at(100))?;
        assert_eq!(pending(&connection, 1_000)?, []);
        let left: i64 =
            connection.query_row("SELECT count(*) FROM fetches", [], |row| row.get(0))?;
        assert_eq!(left, 0);
        Ok(())
    }

    /// The images of what is read offline (DEC-055). What is pending in the
    /// Archive is found once the item leaves it or goes to Favorites.
    #[test]
    fn the_images_of_the_archive_wait_there() -> TestResult {
        let connection = library()?;
        let id = put(&connection, &bookmark(7, Some(COVER)))?;
        let found = || pending(&connection, 0).map(|items| items.len() == 1);
        assert!(found()?);
        items::set_folder(&connection, id, Some(FOLDER))?;
        assert!(found()?, "in a folder");
        items::set_archived(&connection, id, true)?;
        assert!(!found()?, "archived");
        items::set_liked(&connection, id, true)?;
        assert!(found()?, "an archived favorite");
        items::set_liked(&connection, id, false)?;
        assert!(!found()?, "archived again");
        items::set_archived(&connection, id, false)?;
        assert!(found()?, "back in Inbox");
        Ok(())
    }

    /// The cover and the text of the duplicate pass to the kept item only when
    /// it lacks them.
    #[test]
    fn a_merge_leaves_to_download_what_it_brought() -> TestResult {
        // The cover and the text of each, and what the kept item is left to
        // have downloaded, once it had everything of its own.
        type Has = (Option<&'static str>, Option<&'static [&'static str]>);
        let cases: [(Has, Has, Option<&[&str]>); 6] = [
            ((Some(OTHER_COVER), None), (Some(COVER), None), None),
            (
                (Some(OTHER_COVER), None),
                (None, None),
                Some(&[OTHER_COVER]),
            ),
            (
                (Some(OTHER_COVER), None),
                (None, Some(&[DESK])),
                Some(&[OTHER_COVER, DESK]),
            ),
            (
                (None, Some(&[LAMP])),
                (Some(COVER), None),
                Some(&[COVER, LAMP]),
            ),
            ((None, Some(&[])), (Some(COVER), None), None),
            ((None, Some(&[LAMP])), (Some(COVER), Some(&[DESK])), None),
        ];
        for ((cover, images), (kept_cover, kept_images), expected) in cases {
            let mut connection = library()?;
            let duplicate = put(
                &connection,
                &NewItem {
                    remote_id: None,
                    ..bookmark(8, cover)
                },
            )?;
            let kept = put(&connection, &bookmark(7, kept_cover))?;
            for (id, images) in [(duplicate, images), (kept, kept_images)] {
                if let Some(images) = images {
                    content::store(&connection, id, &text("Oak", images))?;
                }
            }
            for item in pending(&connection, 0)? {
                if item.id == kept {
                    fetched(&connection, &item)?;
                }
            }

            let mut transaction = connection.transaction()?;
            items::merge(&mut transaction, duplicate, kept)?;
            transaction.commit()?;
            let found = pending(&connection, 0)?;
            let found = Vec::from_iter(found.into_iter().map(|item| (item.id, item.addresses)));
            let expected = expected.map(|images| (kept, images.iter().map(|&image| image.into())));
            let expected = expected.map(|(kept, images)| (kept, Vec::from_iter(images)));
            assert_eq!(
                found,
                Vec::from_iter(expected),
                "{cover:?}, {images:?} over {kept_cover:?}, {kept_images:?}"
            );
        }
        Ok(())
    }

    /// Three of them have the same time, and the ids say nothing of the order.
    #[test]
    fn the_newest_come_first_and_each_page_goes_on_from_the_last() -> TestResult {
        let connection = library()?;
        let mut stored = Vec::new();
        for (remote_id, second) in (1..).zip([50, 70, 70, 60, 70, 40]) {
            let item = NewItem {
                saved_at: at(second),
                ..bookmark(remote_id, Some(COVER))
            };
            stored.push(put(&connection, &item)?.0);
        }
        assert!(stored.is_sorted());
        let next = |after: Option<&Unfetched>| unfetched(&connection, at(0), after, 2);
        let ids = |page: &[Unfetched]| Vec::from_iter(page.iter().map(|item| item.id.0));
        let expected = [4, 2, 1, 3, 0, 5].map(|place: usize| stored[place]);

        let first = next(None)?;
        assert_eq!(ids(&first), expected[..2]);
        // Nobody said how the first page went; the last of it is gone.
        items::delete(&connection, first[1].id)?;
        let second = next(first.last())?;
        assert_eq!(ids(&second), expected[2..4]);
        for item in &second {
            fetched(&connection, item)?;
        }
        let third = next(second.last())?;
        assert_eq!(ids(&third), expected[4..]);
        assert_eq!(next(third.last())?, []);
        assert_eq!(
            ids(&pending(&connection, 0)?),
            [expected[0], expected[4], expected[5]]
        );
        assert_eq!(unfetched(&connection, at(0), None, 0)?, []);
        Ok(())
    }

    /// A page goes through the items from its own place on, and sorts
    /// nothing; even with few images to download, and statistics that say so.
    #[test]
    fn a_page_reads_the_items_in_their_order() -> TestResult {
        let connection = library()?;
        for remote_id in 1..200 {
            let cover = (remote_id == 100).then_some(COVER);
            put(&connection, &bookmark(remote_id, cover))?;
        }
        for prepare in ["", "ANALYZE"] {
            connection.execute_batch(prepare)?;
            assert_eq!(
                plan(&connection, &query(), [0, 0, 0, 20, 0])?,
                "SEARCH items USING INDEX items_by_saved_at (saved_at<?)\n\
                 SEARCH fetches USING PRIMARY KEY (item_id=? AND kind=?)\n\
                 SEARCH content USING INTEGER PRIMARY KEY (rowid=?) LEFT-JOIN"
            );
        }
        Ok(())
    }

    /// What opens an archived article downloads its images at once, with the
    /// same two ends.
    #[test]
    fn the_images_of_one_item_are_told_wherever_it_is() -> TestResult {
        let connection = library()?;
        let id = put(&connection, &bookmark(7, Some(COVER)))?;
        let other = put(&connection, &bookmark(8, Some(OTHER_COVER)))?;
        let item = only_of(&connection, id)?;
        assert!(pending(&connection, 0)?.contains(&item));

        items::set_archived(&connection, id, true)?;
        content::store(&connection, id, &text("Oak", &[LAMP, COVER, DESK]))?;
        assert!(pending(&connection, 0)?.iter().all(|item| item.id != id));
        let item = only_of(&connection, id)?;
        let expected = Unfetched {
            id,
            saved_at: at(7),
            addresses: [COVER, LAMP, DESK].map(str::to_owned).to_vec(),
            attempts: 0,
        };
        assert_eq!(item, expected);

        // Even one that waits: the user asked for it.
        postpone(&connection, &item, at(100))?;
        let item = only_of(&connection, id)?;
        assert_eq!(item.attempts, 1);
        fetched(&connection, &item)?;
        assert_eq!(of_item(&connection, id)?, None);
        assert_eq!(only_of(&connection, other)?.addresses, [OTHER_COVER]);
        items::delete(&connection, other)?;
        assert_eq!(of_item(&connection, other)?, None);
        Ok(())
    }

    /// The images of `id` to be downloaded, when there are some.
    fn only_of(
        connection: &Connection,
        id: ItemId,
    ) -> Result<Unfetched, Box<dyn std::error::Error>> {
        Ok(of_item(connection, id)?.ok_or("nothing to download")?)
    }

    // --- Every address --------------------------------------------------------

    #[test]
    fn every_image_of_every_item_is_cited_once() -> TestResult {
        let connection = library()?;
        assert_eq!(cited(&connection)?, Vec::<String>::new());
        let nothing = put(&connection, &bookmark(1, None))?;
        content::mark_unavailable(&connection, nothing, ContentSource::Local, at(0))?;
        assert_eq!(cited(&connection)?, Vec::<String>::new());

        // A cover alone, a text alone, and both, archived and all downloaded.
        put(&connection, &bookmark(2, Some(COVER)))?;
        let filed = put(&connection, &bookmark(3, None))?;
        content::store(&connection, filed, &text("Oak", &[LAMP, DESK, LAMP]))?;
        let archived = put(&connection, &bookmark(4, Some(OTHER_COVER)))?;
        let other = "https://example.org/?a=\"1\"&b=é";
        content::store(&connection, archived, &text("Oak", &[COVER, other]))?;
        for item in pending(&connection, 0)? {
            fetched(&connection, &item)?;
        }
        items::set_archived(&connection, archived, true)?;
        let mut addresses = cited(&connection)?;
        addresses.sort();
        assert_eq!(addresses, [LAMP, OTHER_COVER, COVER, DESK, other]);
        Ok(())
    }

    /// The cleaning removes what is not in the list, so a list with a hole
    /// would cost images that the site may no longer have.
    #[test]
    fn a_damaged_row_is_an_error_and_never_a_shorter_list() -> TestResult {
        for (table, damage) in [
            ("content", r#"images = '["https://example.org/a.png", 3]'"#),
            (
                "content",
                r#"images = '["https://example.org/a.png", null]'"#,
            ),
            ("content", r#"images = '[["https://example.org/a.png"]]'"#),
            ("content", r#"images = '["https://example.org/a.png"'"#),
            ("content", "images = '{}'"),
            ("content", "images = ''"),
            ("content", "images = CAST(x'5b22ff225d' AS TEXT)"),
            ("items", "image_url = CAST(x'ff' AS TEXT)"),
        ] {
            let connection = library()?;
            for remote_id in 1..4 {
                let id = put(&connection, &bookmark(remote_id, Some(COVER)))?;
                content::store(&connection, id, &text("Oak", &[DESK]))?;
            }
            let item = pending(&connection, 0)?.remove(1);
            // The schema refuses most of these; a damaged file does not ask it.
            connection.pragma_update(None, "ignore_check_constraints", true)?;
            connection.execute_batch(&format!(
                "UPDATE {table} SET {damage} WHERE rowid = {}",
                item.id.0
            ))?;
            let damaged = LibraryError::InvalidData;
            assert_eq!(cited(&connection), Err(damaged), "{damage}");
            assert_eq!(pending(&connection, 0), Err(damaged), "{damage}");
            assert_eq!(fetched(&connection, &item), Err(damaged), "{damage}");
        }
        Ok(())
    }
}
