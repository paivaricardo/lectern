// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The items of To Read: upsert by Instapaper id without duplicates, read,
//! list by view, change, merge and delete. Written by TAR-050.
//!
//! Each function takes the connection that a closure of
//! [`Library::call`](super::connection::Library::call) has, so that a caller
//! can put several writes in one transaction: the pull applies a page of
//! bookmarks with their tags, the outbox changes an item and queues the
//! action.
//!
//! ```
//! use lectern_core::library::connection::Library;
//! use lectern_core::library::items::{self, NewItem};
//! use lectern_core::library::LibraryError;
//!
//! async fn save(library: &Library, page: Vec<NewItem>) -> Result<(), LibraryError> {
//!     library
//!         .call(move |connection| {
//!             let transaction = connection.transaction()?;
//!             for item in &page {
//!                 items::upsert(&transaction, item)?;
//!             }
//!             Ok(transaction.commit()?)
//!         })
//!         .await
//! }
//! ```
//!
//! Every function but [`merge`] writes with a single statement: it is whole
//! or not at all even outside a transaction.

use jiff::Timestamp;
use rusqlite::{params, Connection, OptionalExtension, Row, Transaction};
use url::Url;

use super::types::{FolderId, Instant, Item, ItemId, Origin, Progress, Residence, TagId, View};
use super::LibraryError;
use crate::instapaper::types::BookmarkId;

/// An item to store: an [`Item`] without its local id, and without the
/// domain, which comes from the URL.
#[derive(Debug, Clone, PartialEq)]
pub struct NewItem {
    pub origin: Origin,
    pub residence: Residence,
    /// Only for an item on Instapaper.
    pub remote_id: Option<BookmarkId>,
    pub url: Option<String>,
    pub title: Option<String>,
    pub author: Option<String>,
    pub description: Option<String>,
    pub image_url: Option<String>,
    /// A folder of Instapaper, when the item lives there.
    pub folder_id: Option<FolderId>,
    pub archived: bool,
    pub liked: bool,
    /// The percentage from 0.0 to 1.0: the schema refuses any other.
    pub progress: Option<Progress>,
    pub saved_at: Timestamp,
    pub published_at: Option<Timestamp>,
}

impl NewItem {
    /// An item of which nothing else is known yet.
    pub fn new(origin: Origin, residence: Residence, saved_at: Timestamp) -> Self {
        Self {
            origin,
            residence,
            remote_id: None,
            url: None,
            title: None,
            author: None,
            description: None,
            image_url: None,
            folder_id: None,
            archived: false,
            liked: false,
            progress: None,
            saved_at,
            published_at: None,
        }
    }
}

/// What [`upsert`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Upserted {
    /// The item is new in the library.
    Inserted,
    /// The item was in the library, and changed.
    Updated,
    /// The item was in the library, with nothing to change.
    Unchanged,
}

/// The columns of an item, in the order [`from_row`] reads them.
pub(super) const COLUMNS: &str = "
    items.id, items.origin, items.residence, items.remote_id, items.url, items.domain,
    items.title, items.author, items.description, items.image_url, items.folder_id,
    items.archived, items.liked, items.progress, items.progress_at, items.saved_at,
    items.published_at, items.seen";

/// The item in a row of [`COLUMNS`].
pub(super) fn from_row(row: &Row<'_>) -> rusqlite::Result<Item> {
    let percentage: Option<f64> = row.get(13)?;
    let timestamp: Option<Instant> = row.get(14)?;
    Ok(Item {
        id: row.get(0)?,
        origin: row.get(1)?,
        residence: row.get(2)?,
        remote_id: row.get(3)?,
        url: row.get(4)?,
        domain: row.get(5)?,
        title: row.get(6)?,
        author: row.get(7)?,
        description: row.get(8)?,
        image_url: row.get(9)?,
        folder_id: row.get(10)?,
        archived: row.get(11)?,
        liked: row.get(12)?,
        // The schema stores both or neither.
        progress: percentage
            .zip(timestamp)
            .map(|(percentage, Instant(timestamp))| Progress {
                percentage,
                timestamp,
            }),
        saved_at: row.get::<_, Instant>(15)?.0,
        published_at: row.get::<_, Option<Instant>>(16)?.map(|instant| instant.0),
        seen: row.get(17)?,
    })
}

/// The columns an upsert may change in an item already stored...
const UPDATED: &str = "
    url, domain, title, author, description, image_url, published_at,
    folder_id, archived, liked, saved_at, progress, progress_at";

/// ...and what it leaves in each. The server wins, but what a bookmark lacks
/// erases nothing, and the newer progress stays.
const UPDATED_VALUES: &str = "
    COALESCE(excluded.url, items.url),
    CASE WHEN excluded.url IS NULL THEN items.domain ELSE excluded.domain END,
    COALESCE(excluded.title, items.title),
    COALESCE(excluded.author, items.author),
    COALESCE(excluded.description, items.description),
    COALESCE(excluded.image_url, items.image_url),
    COALESCE(excluded.published_at, items.published_at),
    excluded.folder_id,
    excluded.archived,
    excluded.liked,
    excluded.saved_at,
    CASE WHEN items.progress_at >= excluded.progress_at THEN items.progress
         ELSE COALESCE(excluded.progress, items.progress) END,
    CASE WHEN items.progress_at >= excluded.progress_at THEN items.progress_at
         ELSE COALESCE(excluded.progress_at, items.progress_at) END";

/// What was seen of an item that a pull updates (it is no column of
/// [`UPDATED`]: Instapaper knows only the place). The schema's triggers take
/// it as far as the new place when that is further on. This is the other
/// way: an article that was finished (a place of 1) and that a newer, lower
/// place says was begun again, elsewhere, is no longer finished, and what
/// was seen goes down to the place. Every other change of the place leaves
/// it where it is.
const SEEN_AFTER_PULL: &str = "
    CASE WHEN items.progress >= 1.0
              AND (CASE WHEN items.progress_at >= excluded.progress_at THEN items.progress
                        ELSE COALESCE(excluded.progress, items.progress) END) < 1.0
         THEN CASE WHEN items.progress_at >= excluded.progress_at THEN items.progress
                   ELSE COALESCE(excluded.progress, items.progress) END
         ELSE items.seen END";

/// Stores `item`: inserts it, or updates the item that has its `remote_id`.
/// An item without a remote id is always inserted.
///
/// An update takes the new values, as the server wins, with two exceptions:
/// a value the new item lacks (a title, a URL, an author) erases nothing, and
/// the progress with the later time stays. The local id, the origin, the
/// tags, the content and the queued actions of the item are untouched. An
/// item with nothing to change keeps its row as it is, which spares indexing
/// its text again for the search; only SQLite's counter of the ids moves on,
/// as with every upsert into a table with `AUTOINCREMENT`, and leaves a gap.
///
/// An item on Instapaper only goes into a folder that is there too
/// (DEC-052); any other one is refused, as is a folder that does not exist.
pub fn upsert(connection: &Connection, item: &NewItem) -> Result<(ItemId, Upserted), LibraryError> {
    check_folder(connection, item.residence, item.folder_id)?;
    // With one connection and one call at a time, nothing stores this remote
    // id between the two statements.
    let stored: Option<ItemId> = connection
        .prepare_cached("SELECT id FROM items WHERE remote_id = ?1")?
        .query_row([item.remote_id], |row| row.get(0))
        .optional()?;
    let changed = connection
        .prepare_cached(&format!(
            "INSERT INTO items (
                 origin, residence, remote_id, url, domain, title, author, description,
                 image_url, folder_id, archived, liked, progress, progress_at, saved_at,
                 published_at
             )
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
             ON CONFLICT (remote_id) DO UPDATE SET ({UPDATED}) = ({UPDATED_VALUES}),
                 seen = {SEEN_AFTER_PULL}
             WHERE ({UPDATED}) IS NOT ({UPDATED_VALUES})"
        ))?
        .execute(params![
            item.origin,
            item.residence,
            item.remote_id,
            item.url,
            item.url.as_deref().and_then(domain),
            item.title,
            item.author,
            item.description,
            item.image_url,
            item.folder_id,
            item.archived,
            item.liked,
            item.progress.map(|progress| progress.percentage),
            item.progress.map(|progress| Instant(progress.timestamp)),
            Instant(item.saved_at),
            item.published_at.map(Instant),
        ])?;
    Ok(match (stored, changed) {
        (None, _) => (ItemId(connection.last_insert_rowid()), Upserted::Inserted),
        (Some(id), 0) => (id, Upserted::Unchanged),
        (Some(id), _) => (id, Upserted::Updated),
    })
}

/// The host of `url`, when it has one.
fn domain(url: &str) -> Option<String> {
    Url::parse(url).ok()?.host_str().map(str::to_owned)
}

/// Refuses a folder only in Lectern for an item that lives on Instapaper,
/// where nobody would find it (DEC-052); and a folder that does not exist.
fn check_folder(
    connection: &Connection,
    residence: Residence,
    folder: Option<FolderId>,
) -> Result<(), LibraryError> {
    let Some(folder) = folder else {
        return Ok(());
    };
    let home: Residence = connection
        .prepare_cached("SELECT residence FROM folders WHERE id = ?1")?
        .query_row([folder], |row| row.get(0))?;
    if residence == Residence::Instapaper && home == Residence::Local {
        return Err(LibraryError::LocalFolder);
    }
    Ok(())
}

/// The item `id`; [`LibraryError::NotFound`] when there is none.
pub fn get(connection: &Connection, id: ItemId) -> Result<Item, LibraryError> {
    Ok(connection
        .prepare_cached(&format!("SELECT {COLUMNS} FROM items WHERE id = ?1"))?
        .query_row([id], from_row)?)
}

/// The item of the bookmark `id`, if it is in the library.
pub fn find_by_remote_id(
    connection: &Connection,
    id: BookmarkId,
) -> Result<Option<Item>, LibraryError> {
    Ok(connection
        .prepare_cached(&format!("SELECT {COLUMNS} FROM items WHERE remote_id = ?1"))?
        .query_row([id], from_row)
        .optional()?)
}

/// The item saved from `url`, if there is one, to know whether it is already
/// in To Read. The URL is compared as it was stored.
///
/// A document is never the answer: the copy that "Save to My Documents"
/// makes is independent of the bookmark with the same URL (DEC-054). When
/// several items have the URL, the one with a bookmark id comes first, then
/// the oldest: the save that waits in the outbox finds the bookmark that the
/// pull brought, and not itself.
pub fn find_by_url(connection: &Connection, url: &str) -> Result<Option<Item>, LibraryError> {
    Ok(connection
        .prepare_cached(&by_url())?
        .query_row([url], from_row)
        .optional()?)
}

/// The query of [`find_by_url`].
fn by_url() -> String {
    format!(
        "SELECT {COLUMNS} FROM items WHERE url = ?1 AND origin <> 'document'
         ORDER BY remote_id IS NULL, id LIMIT 1"
    )
}

/// Where a page of a list ends, and the next one begins.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Cursor {
    pub saved_at: Timestamp,
    pub id: ItemId,
}

impl From<&Item> for Cursor {
    fn from(item: &Item) -> Self {
        Self {
            saved_at: item.saved_at,
            id: item.id,
        }
    }
}

/// A page of `view`, newest first: at most `limit` items, from the first one
/// or from the one after `after`, which is the [`Cursor`] of the last item of
/// the page before.
///
/// Two items saved in the same second are told apart by their ids. The page
/// begins at a place in the order, not at a count of items, so an item that
/// is saved, archived or deleted between two pages neither repeats nor hides
/// another one; nor does it matter whether the last item is still there.
///
/// Inbox has the items that are neither archived nor in a folder (DEC-058).
/// Favorites, a folder and a tag have all of theirs, archived or not.
pub fn list(
    connection: &Connection,
    view: View,
    after: Option<Cursor>,
    limit: u32,
) -> Result<Vec<Item>, LibraryError> {
    let (filter, argument) = filter(view);
    // The first page begins after a place that no item can take.
    let (saved_at, id) = after.map_or((i64::MAX, i64::MAX), |cursor| {
        (cursor.saved_at.as_second(), cursor.id.0)
    });
    let mut statement = connection.prepare_cached(&page(filter))?;
    let items = statement.query_map([argument, saved_at, id, limit.into()], from_row)?;
    Ok(items.collect::<rusqlite::Result<_>>()?)
}

/// How many items `view` has, for the counts of the sidebar.
///
/// Inbox, a folder and a tag are counted in their indexes. The Archive reads
/// an index whole, and Favorites every item once: under ten milliseconds for
/// twenty thousand, even in a debug build.
pub fn count(connection: &Connection, view: View) -> Result<u64, LibraryError> {
    let (filter, argument) = filter(view);
    let items: i64 = connection
        .prepare_cached(&total(filter))?
        .query_row([argument], |row| row.get(0))?;
    // A count is never negative.
    Ok(items.unsigned_abs())
}

/// The query of [`count`].
fn total(filter: &str) -> String {
    format!("SELECT count(*) FROM items WHERE {filter}")
}

/// Which items a view holds: a condition on `items` with the parameter `?1`,
/// and its value.
pub(super) fn filter(view: View) -> (&'static str, i64) {
    match view {
        View::Inbox => ("items.archived = ?1 AND items.folder_id IS NULL", 0),
        View::Archive => ("items.archived = ?1", 1),
        View::Liked => ("items.liked = ?1", 1),
        View::Folder(FolderId(id)) => ("items.folder_id = ?1", id),
        View::Tag(TagId(id)) => (
            "items.id IN (SELECT item_id FROM item_tags WHERE tag_id = ?1)",
            id,
        ),
    }
}

/// The query of a page of the items that fit `filter`.
fn page(filter: &str) -> String {
    format!(
        "SELECT {COLUMNS} FROM items
         WHERE {filter} AND (items.saved_at, items.id) < (?2, ?3)
         ORDER BY items.saved_at DESC, items.id DESC
         LIMIT ?4"
    )
}

/// What an article says about itself, to change in an item: what is `None`
/// stays as it is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Details {
    pub title: Option<String>,
    pub author: Option<String>,
    pub description: Option<String>,
    pub image_url: Option<String>,
    pub published_at: Option<Timestamp>,
}

/// Where an item is: in Inbox, in a folder or in the Archive.
///
/// Lectern puts an item in one of them only (DEC-060). Instapaper could still
/// send a bookmark that is archived and in a folder: [`upsert`] stores it as it
/// came, and it is in both lists until it moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Place {
    pub archived: bool,
    pub folder_id: Option<FolderId>,
}

impl From<&Item> for Place {
    fn from(item: &Item) -> Self {
        Self {
            archived: item.archived,
            folder_id: item.folder_id,
        }
    }
}

/// Puts the item `id` in the Archive, and so out of its folder; or takes it
/// out, to Inbox. Returns the place it had, to undo the move with
/// [`set_place`].
pub fn set_archived(
    connection: &Connection,
    id: ItemId,
    archived: bool,
) -> Result<Place, LibraryError> {
    let place = Place {
        archived,
        folder_id: None,
    };
    set_place(connection, id, place)
}

/// Puts the item `id` in a folder, and so out of the Archive; or takes it out
/// of its folder, to Inbox. Returns the place it had, to undo the move with
/// [`set_place`], which refuses the same folders as this.
pub fn set_folder(
    connection: &Connection,
    id: ItemId,
    folder_id: Option<FolderId>,
) -> Result<Place, LibraryError> {
    let place = Place {
        archived: false,
        folder_id,
    };
    set_place(connection, id, place)
}

/// Puts the item `id` in `place`, whole, and returns the one it had: to undo
/// a move, or to copy the place of another item.
///
/// An item on Instapaper only goes into a folder that is there too
/// (DEC-052); any other one is refused, as is a folder that does not exist,
/// such as one deleted since the move to undo.
pub fn set_place(connection: &Connection, id: ItemId, place: Place) -> Result<Place, LibraryError> {
    let item = get(connection, id)?;
    check_folder(connection, item.residence, place.folder_id)?;
    found(connection.execute(
        "UPDATE items SET archived = ?2, folder_id = ?3 WHERE id = ?1",
        params![id, place.archived, place.folder_id],
    )?)?;
    Ok(Place::from(&item))
}

/// Puts the item `id` in Favorites, or takes it out.
pub fn set_liked(connection: &Connection, id: ItemId, liked: bool) -> Result<(), LibraryError> {
    found(connection.execute(
        "UPDATE items SET liked = ?2 WHERE id = ?1",
        params![id, liked],
    )?)
}

/// Records how far the reader has got in the item `id`.
///
/// This is the reader's own position, so it replaces the stored one whatever
/// its time; a position that comes from Instapaper goes through [`upsert`],
/// where the newer one wins.
///
/// What was seen goes as far as the place when that is further on (the
/// schema's triggers), and stays when the place goes back, but for an article
/// that was finished: a place below 1 on one that was at 1 says it is begun
/// again, and what was seen goes down to the place. [`set_seen`] follows, with
/// what the reader really saw.
pub fn set_progress(
    connection: &Connection,
    id: ItemId,
    progress: Progress,
) -> Result<(), LibraryError> {
    found(connection.execute(
        "UPDATE items SET progress = ?2, progress_at = ?3,
             seen = CASE WHEN progress >= 1.0 AND ?2 < 1.0 THEN ?2 ELSE seen END
         WHERE id = ?1",
        params![id, progress.percentage, Instant(progress.timestamp)],
    )?)
}

/// Records what the reader has seen of the item `id`: the share of the article
/// down to the last visible line, from 0.0 to 1.0.
///
/// It replaces the stored one, going back too (back in the text lowers it), but
/// never to less than the place: what was seen is never behind it.
/// [`set_progress`] and an upsert already take it as far as the place they
/// write, so this is called after them. Fails with [`LibraryError::Statement`]
/// for a number that is not from 0.0 to 1.0, and with
/// [`LibraryError::NotFound`] when there is no such item.
pub fn set_seen(connection: &Connection, id: ItemId, seen: f64) -> Result<(), LibraryError> {
    // A NaN would be stored as NULL, and say that nothing was seen.
    if !(0.0..=1.0).contains(&seen) {
        return Err(LibraryError::Statement);
    }
    found(connection.execute(
        "UPDATE items SET seen = MAX(?2, COALESCE(progress, 0.0)) WHERE id = ?1",
        params![id, seen],
    )?)
}

/// Changes what the item `id` says about its article: the title or the
/// description the user edited, or what the extraction of a saved URL found.
pub fn set_details(
    connection: &Connection,
    id: ItemId,
    details: &Details,
) -> Result<(), LibraryError> {
    found(connection.execute(
        "UPDATE items SET
             title = COALESCE(?2, title),
             author = COALESCE(?3, author),
             description = COALESCE(?4, description),
             image_url = COALESCE(?5, image_url),
             published_at = COALESCE(?6, published_at)
         WHERE id = ?1",
        params![
            id,
            details.title,
            details.author,
            details.description,
            details.image_url,
            details.published_at.map(Instant),
        ],
    )?)
}

/// Marks the item `id` as living on Instapaper too, with the id of its
/// bookmark once the server gave it one. Without it, an id the item already
/// has stays.
///
/// Fails with [`LibraryError::Duplicate`] when another item has that
/// bookmark: then the two are one, and [`merge`] joins them. An item in a
/// folder only in Lectern is refused (DEC-052): it leaves the folder first.
/// An item that has a bookmark is not given a different one: that is a bug of
/// the caller, [`LibraryError::Statement`], since the actions in the outbox
/// would go on to the old one.
pub fn set_on_instapaper(
    connection: &Connection,
    id: ItemId,
    remote_id: Option<BookmarkId>,
) -> Result<(), LibraryError> {
    let (folder, stored): (Option<FolderId>, Option<BookmarkId>) = connection.query_row(
        "SELECT folder_id, remote_id FROM items WHERE id = ?1",
        [id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    if stored.is_some() && remote_id.is_some() && remote_id != stored {
        tracing::warn!("an item with a bookmark was not given another one");
        return Err(LibraryError::Statement);
    }
    check_folder(connection, Residence::Instapaper, folder)?;
    found(connection.execute(
        "UPDATE items SET residence = 'instapaper', remote_id = COALESCE(?2, remote_id)
         WHERE id = ?1",
        params![id, remote_id],
    )?)
}

/// Marks the item `id` as living only in Lectern, with no bookmark.
pub fn set_local_only(connection: &Connection, id: ItemId) -> Result<(), LibraryError> {
    found(connection.execute(
        "UPDATE items SET residence = 'local', remote_id = NULL WHERE id = ?1",
        [id],
    )?)
}

/// Whether the owner chose that the item `id` stays in Lectern ("Save Only in
/// Lectern", or "Keep in Lectern" to the question of turning the sync on).
/// [`LibraryError::NotFound`] if there is no such item.
pub fn stays_local(connection: &Connection, id: ItemId) -> Result<bool, LibraryError> {
    Ok(connection
        .prepare_cached("SELECT stays_local FROM items WHERE id = ?1")?
        .query_row([id], |row| row.get(0))?)
}

/// Sets, or clears, the owner's choice that the item `id` stays in Lectern.
/// Only the choice: where the item lives is [`set_on_instapaper`] and
/// [`set_local_only`], and neither touches it. [`LibraryError::NotFound`] if
/// there is no such item.
pub fn set_stays_local(
    connection: &Connection,
    id: ItemId,
    stays: bool,
) -> Result<(), LibraryError> {
    found(connection.execute(
        "UPDATE items SET stays_local = ?2 WHERE id = ?1",
        params![id, stays],
    )?)
}

/// The items that turning the sync on could send to Instapaper, newest first,
/// for the question "send them, or keep them in Lectern?" (DEC-061).
///
/// An item counts when it lives only in Lectern, came from a URL or a file
/// (not a document or a feed), the owner has not chosen that it stays
/// ([`stays_local`]), and Instapaper could take it: it has a URL or a stored
/// text to upload, and it is in no folder or in one that lives on Instapaper
/// (a folder only in Lectern is a choice too).
pub fn unsent(connection: &Connection) -> Result<Vec<ItemId>, LibraryError> {
    let mut statement = connection.prepare_cached(
        "SELECT items.id
         FROM items LEFT JOIN folders ON folders.id = items.folder_id
         WHERE items.residence = 'local'
           AND items.origin = 'url'
           AND items.stays_local = 0
           AND (items.folder_id IS NULL OR folders.residence = 'instapaper')
           AND (items.url IS NOT NULL
                OR EXISTS (SELECT 1 FROM content
                           WHERE content.item_id = items.id AND content.state = 'ready'))
         ORDER BY items.saved_at DESC, items.id DESC",
    )?;
    let ids = statement.query_map([], |row| row.get(0))?;
    Ok(ids.collect::<rusqlite::Result<_>>()?)
}

/// Deletes the item `id`, with its tags and its content. Its actions in the
/// outbox stay, with the bookmark they target and no item.
pub fn delete(connection: &Connection, id: ItemId) -> Result<(), LibraryError> {
    found(connection.execute("DELETE FROM items WHERE id = ?1", [id])?)
}

/// Puts back an item that was deleted, as it was and with the id it had: no
/// other can have taken it, since the ids are never used again. Its tags, its
/// content and its actions in the outbox are the caller's.
///
/// Never writes over an item: [`LibraryError::Duplicate`] when one has the id,
/// or the bookmark. A folder is refused as in [`upsert`].
pub fn restore(connection: &Connection, item: &Item) -> Result<(), LibraryError> {
    check_folder(connection, item.residence, item.folder_id)?;
    connection.execute(
        "INSERT INTO items (
             id, origin, residence, remote_id, url, domain, title, author, description,
             image_url, folder_id, archived, liked, progress, progress_at, saved_at,
             published_at, seen
         )
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)",
        params![
            item.id,
            item.origin,
            item.residence,
            item.remote_id,
            item.url,
            item.domain,
            item.title,
            item.author,
            item.description,
            item.image_url,
            item.folder_id,
            item.archived,
            item.liked,
            item.progress.map(|progress| progress.percentage),
            item.progress.map(|progress| progress.timestamp.as_second()),
            item.saved_at.as_second(),
            item.published_at.map(Timestamp::as_second),
            item.seen,
        ],
    )?;
    Ok(())
}

/// How many items have a bookmark on Instapaper: those that [`detach_all`]
/// deletes.
pub fn count_on_instapaper(connection: &Connection) -> Result<u64, LibraryError> {
    let items: i64 = connection.query_row(
        "SELECT count(*) FROM items WHERE remote_id IS NOT NULL",
        [],
        |row| row.get(0),
    )?;
    // A count is never negative.
    Ok(items.unsigned_abs())
}

/// Takes the items off Instapaper, for a change of account (DEC-053): the
/// bookmarks of the account are deleted, with their tags and their content.
///
/// An item that was never sent exists only in Lectern, so it stays, as a
/// local one, and in its folder. The `detach_all` of the tags and of the
/// folders come after this, and the queue is the caller's.
pub fn detach_all(transaction: &Transaction<'_>) -> Result<(), LibraryError> {
    transaction.execute("DELETE FROM items WHERE remote_id IS NOT NULL", [])?;
    transaction.execute(
        "UPDATE items SET residence = 'local' WHERE residence = 'instapaper'",
        [],
    )?;
    Ok(())
}

/// Whether a statement on one item changed it: if not, it is not there.
fn found(changed: usize) -> Result<(), LibraryError> {
    if changed == 0 {
        return Err(LibraryError::NotFound);
    }
    Ok(())
}

/// Joins two items of the same bookmark: what `duplicate` has passes to
/// `kept`, and `duplicate` is deleted.
///
/// This is for a save that Instapaper answers with a bookmark another item
/// already has, or whose bookmark a pull brought first. So `kept` is the item
/// with the bookmark id, and `duplicate` lives on Instapaper with no id yet.
/// Any other pair is refused with [`LibraryError::Statement`], as a bug of
/// the caller: the same item twice, two different bookmarks, or an item or a
/// document that lives only in Lectern, which is no bookmark (DEC-054).
///
/// What the article is stays as `kept` has it, and `duplicate` fills in what
/// it lacks: the URL, the title, the author, the description, the image and
/// the publication date. The later `saved_at`, the newer progress and a like
/// on either side stay. `kept` gets the tags of both, the more complete text,
/// and the actions in the outbox, in their order and with its bookmark id;
/// the local id that an action keeps in its data belongs to the outbox, which
/// changes it.
///
/// Where the item is follows `duplicate`, because it is the later save: in
/// Inbox, out of the Archive and of any folder, unless the save named another
/// place, as on Instapaper. This holds only when the save has just been
/// answered with a bookmark that the library already had. When a pull brought
/// the bookmark, after a save whose answer never came, the newer place is the
/// one of `kept`, and nothing would correct it later: the caller first copies
/// it to `duplicate`, with [`set_place`] and the [`Place`] of `kept`, except
/// when an action on `duplicate` still in the outbox moves it.
///
/// The merge is whole or not at all, even if the caller goes on after an
/// error and commits its transaction.
pub fn merge(
    transaction: &mut Transaction<'_>,
    duplicate: ItemId,
    kept: ItemId,
) -> Result<(), LibraryError> {
    let savepoint = transaction.savepoint()?;
    let bookmark = get(&savepoint, kept)?.remote_id;
    let waiting = get(&savepoint, duplicate)?;
    if bookmark.is_none()
        || waiting.remote_id.is_some()
        || waiting.residence != Residence::Instapaper
    {
        tracing::warn!("two items that are not the same bookmark were not merged");
        return Err(LibraryError::Statement);
    }

    savepoint.execute(
        "UPDATE items SET
             url = COALESCE(items.url, duplicate.url),
             domain = CASE WHEN items.url IS NULL THEN duplicate.domain ELSE items.domain END,
             title = COALESCE(items.title, duplicate.title),
             author = COALESCE(items.author, duplicate.author),
             description = COALESCE(items.description, duplicate.description),
             image_url = COALESCE(items.image_url, duplicate.image_url),
             published_at = COALESCE(items.published_at, duplicate.published_at),
             archived = duplicate.archived,
             folder_id = duplicate.folder_id,
             liked = MAX(items.liked, duplicate.liked),
             saved_at = MAX(items.saved_at, duplicate.saved_at),
             progress = CASE WHEN items.progress_at >= duplicate.progress_at THEN items.progress
                             ELSE COALESCE(duplicate.progress, items.progress) END,
             progress_at = CASE WHEN items.progress_at >= duplicate.progress_at THEN items.progress_at
                                ELSE COALESCE(duplicate.progress_at, items.progress_at) END,
             seen = CASE
                 -- A finished place that a newer, lower one replaces: the
                 -- article is begun again, and what was seen is what the
                 -- newer place had seen, not the end of the older.
                 WHEN (items.progress >= 1.0 OR duplicate.progress >= 1.0)
                      AND (CASE WHEN items.progress_at >= duplicate.progress_at THEN items.progress
                                ELSE COALESCE(duplicate.progress, items.progress) END) < 1.0
                 THEN CASE WHEN items.progress_at >= duplicate.progress_at THEN items.seen
                           ELSE duplicate.seen END
                 WHEN items.seen IS NULL THEN duplicate.seen
                 WHEN duplicate.seen IS NULL THEN items.seen
                 ELSE MAX(items.seen, duplicate.seen) END
         FROM items AS duplicate
         WHERE duplicate.id = ?1 AND items.id = ?2",
        [duplicate, kept],
    )?;
    savepoint.execute(
        "INSERT INTO item_tags (item_id, tag_id)
         SELECT ?2, tag_id FROM item_tags WHERE item_id = ?1
         ON CONFLICT (item_id, tag_id) DO NOTHING",
        [duplicate, kept],
    )?;
    if completeness(&savepoint, duplicate)? > completeness(&savepoint, kept)? {
        savepoint.execute("DELETE FROM content WHERE item_id = ?1", [kept])?;
        savepoint.execute(
            "UPDATE content SET item_id = ?2 WHERE item_id = ?1",
            [duplicate, kept],
        )?;
    }
    savepoint.execute(
        "UPDATE outbox SET item_id = ?2, remote_id = COALESCE(remote_id, ?3)
         WHERE item_id = ?1",
        params![duplicate, kept, bookmark],
    )?;
    delete(&savepoint, duplicate)?;
    Ok(savepoint.commit()?)
}

/// How complete the text of an item is, the greater the more: first one that
/// is not a preview behind a paywall, then the longer one, in bytes, as
/// SQLite's `length` stops at a NUL. `None` without a text, or with one marked
/// unavailable: that mark is about the attempt to fetch it, so it passes to no
/// other item.
fn completeness(connection: &Connection, id: ItemId) -> Result<Option<(bool, i64)>, LibraryError> {
    Ok(connection
        .query_row(
            "SELECT NOT paywalled, octet_length(plain_text) FROM content
             WHERE item_id = ?1 AND state = 'ready'",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?)
}

#[cfg(test)]
mod tests {
    use rusqlite::types::Value;

    use super::*;
    use crate::library::connection::Library;
    use crate::library::testing::{at, check_index, empty_library, plan, rows, search};

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    /// A folder that lives on Instapaper, one only in Lectern, another on
    /// Instapaper, and one created offline that Instapaper does not know yet.
    const REMOTE_FOLDER: FolderId = FolderId(1);
    const LOCAL_FOLDER: FolderId = FolderId(2);
    const OTHER_REMOTE_FOLDER: FolderId = FolderId(3);
    const UNPUSHED_FOLDER: FolderId = FolderId(4);

    const RUST: TagId = TagId(1);
    const GNOME: TagId = TagId(2);

    /// A library with four folders and two tags.
    fn library() -> Result<Connection, Box<dyn std::error::Error>> {
        let connection = empty_library()?;
        connection.execute_batch(
            "INSERT INTO folders (id, residence, remote_id, title, position)
             VALUES (1, 'instapaper', 71, 'Someday', 1), (2, 'local', NULL, 'Only here', 2),
                    (3, 'instapaper', 73, 'Work', 3), (4, 'instapaper', NULL, 'New', 4);
             INSERT INTO tags (id, name) VALUES (1, 'rust'), (2, 'gnome');",
        )?;
        Ok(connection)
    }

    #[expect(clippy::unnecessary_wraps, reason = "as the fields take it")]
    fn text(value: &str) -> Option<String> {
        Some(value.to_owned())
    }

    #[expect(clippy::unnecessary_wraps, reason = "as the fields take it")]
    fn progress(percentage: f64, second: i64) -> Option<Progress> {
        Some(Progress {
            percentage,
            timestamp: at(second),
        })
    }

    /// A bookmark as the pull stores it, with every field filled in.
    fn bookmark(remote_id: i64) -> NewItem {
        NewItem {
            origin: Origin::Instapaper,
            residence: Residence::Instapaper,
            remote_id: Some(BookmarkId(remote_id)),
            url: text("https://www.example.org/articles/one?ref=home"),
            title: text("A walnut desk"),
            author: text("Inês Carvalho"),
            description: text("How it was made"),
            image_url: text("https://cdn.example.org/desk.jpg"),
            folder_id: Some(REMOTE_FOLDER),
            archived: true,
            liked: true,
            progress: progress(0.25, 500),
            saved_at: at(1_000),
            published_at: Some(at(900)),
        }
    }

    /// A URL saved only in Lectern.
    fn saved_url(url: &str, second: i64) -> NewItem {
        NewItem {
            url: text(url),
            ..NewItem::new(Origin::Url, Residence::Local, at(second))
        }
    }

    /// The id `upsert` gives `item`.
    fn store(connection: &Connection, item: &NewItem) -> Result<ItemId, LibraryError> {
        upsert(connection, item).map(|(id, _)| id)
    }

    fn put_tag(connection: &Connection, item: ItemId, tag: TagId) -> rusqlite::Result<usize> {
        connection.execute(
            "INSERT INTO item_tags (item_id, tag_id) VALUES (?1, ?2)",
            params![item, tag],
        )
    }

    /// Stores a ready text of `plain_text` for `item`.
    fn put_text(
        connection: &Connection,
        item: ItemId,
        plain_text: &str,
        paywalled: bool,
    ) -> rusqlite::Result<usize> {
        connection.execute(
            "INSERT INTO content
                 (item_id, state, markdown, plain_text, paywalled, source, fetched_at)
             VALUES (?1, 'ready', '# ' || ?2, ?2, ?3, 'local', 0)",
            params![item, plain_text, paywalled],
        )
    }

    /// Everything the library holds, to compare before and after.
    fn snapshot(connection: &Connection) -> rusqlite::Result<Vec<Vec<Vec<Value>>>> {
        [
            "SELECT * FROM items ORDER BY id",
            "SELECT * FROM item_tags ORDER BY item_id, tag_id",
            "SELECT * FROM content ORDER BY item_id",
            "SELECT * FROM fetches ORDER BY item_id, kind",
            "SELECT * FROM outbox ORDER BY id",
            "SELECT * FROM folders ORDER BY id",
            "SELECT * FROM tags ORDER BY id",
        ]
        .iter()
        .map(|query| rows(connection, query))
        .collect()
    }

    // --- Store and read ------------------------------------------------------

    #[test]
    fn a_stored_item_is_read_back_whole() -> TestResult {
        let connection = library()?;
        let new = bookmark(500);
        let (id, upserted) = upsert(&connection, &new)?;
        assert_eq!(upserted, Upserted::Inserted);

        let item = Item {
            id,
            origin: Origin::Instapaper,
            residence: Residence::Instapaper,
            remote_id: Some(BookmarkId(500)),
            url: new.url,
            domain: text("www.example.org"),
            title: new.title,
            author: new.author,
            description: new.description,
            image_url: new.image_url,
            folder_id: Some(REMOTE_FOLDER),
            archived: true,
            liked: true,
            progress: progress(0.25, 500),
            saved_at: at(1_000),
            published_at: Some(at(900)),
            // Instapaper has only the place: what was seen is as far.
            seen: Some(0.25),
        };
        assert_eq!(get(&connection, id)?, item);
        assert_eq!(find_by_remote_id(&connection, BookmarkId(500))?, Some(item));
        assert_eq!(search(&connection, "walnut")?, [id]);
        Ok(check_index(&connection)?)
    }

    #[test]
    fn an_item_with_nothing_but_its_origin_is_read_back() -> TestResult {
        let connection = library()?;
        let new = NewItem::new(Origin::Document, Residence::Local, at(7));
        let id = store(&connection, &new)?;
        let item = get(&connection, id)?;
        assert_eq!((item.url, item.domain, item.progress), (None, None, None));
        assert_eq!((item.archived, item.liked), (false, false));
        assert_eq!((item.saved_at, item.published_at), (at(7), None));
        Ok(())
    }

    #[test]
    fn an_item_that_is_not_there_is_not_found() -> TestResult {
        let connection = library()?;
        assert_eq!(
            get(&connection, ItemId(9)).unwrap_err(),
            LibraryError::NotFound
        );
        assert_eq!(find_by_remote_id(&connection, BookmarkId(9))?, None);
        Ok(())
    }

    #[test]
    fn an_instant_out_of_range_is_invalid_data() -> TestResult {
        let connection = library()?;
        connection.execute(
            "INSERT INTO items (id, origin, residence, saved_at) VALUES (1, 'url', 'local', ?1)",
            [i64::MAX],
        )?;
        assert_eq!(
            get(&connection, ItemId(1)).unwrap_err(),
            LibraryError::InvalidData
        );
        Ok(())
    }

    #[test]
    fn the_domain_is_the_host_of_the_url() -> TestResult {
        let connection = library()?;
        for (url, domain) in [
            (
                "https://Blog.Example.org:8080/a?b#c",
                text("blog.example.org"),
            ),
            ("http://user:word@example.org/", text("example.org")),
            ("https://192.0.2.7/a", text("192.0.2.7")),
            ("mailto:someone@example.org", None),
            ("not a url", None),
        ] {
            let id = store(&connection, &saved_url(url, 0))?;
            assert_eq!(get(&connection, id)?.domain, domain, "{url}");
        }
        Ok(())
    }

    #[test]
    fn the_same_bookmark_twice_leaves_the_database_equal() -> TestResult {
        let connection = library()?;
        let page = [
            bookmark(500),
            NewItem {
                title: None,
                url: text("https://example.org/two"),
                progress: None,
                folder_id: None,
                published_at: None,
                ..bookmark(501)
            },
        ];
        for item in &page {
            assert_eq!(upsert(&connection, item)?.1, Upserted::Inserted);
        }
        let before = snapshot(&connection)?;
        let written = connection.total_changes();

        for item in &page {
            assert_eq!(upsert(&connection, item)?.1, Upserted::Unchanged);
        }
        assert_eq!(snapshot(&connection)?, before);
        // No row is even rewritten with the same values: that would index the
        // item's text again.
        assert_eq!(connection.total_changes(), written);
        Ok(check_index(&connection)?)
    }

    #[test]
    fn items_without_a_remote_id_never_collide() -> TestResult {
        let connection = library()?;
        let url = saved_url("https://example.org/", 1);
        let first = upsert(&connection, &url)?;
        let second = upsert(&connection, &url)?;
        assert_eq!(
            (first.1, second.1),
            (Upserted::Inserted, Upserted::Inserted)
        );
        assert_ne!(first.0, second.0);
        Ok(())
    }

    #[test]
    fn an_upsert_takes_what_the_server_says() -> TestResult {
        let connection = library()?;
        let bare = NewItem {
            remote_id: Some(BookmarkId(500)),
            ..NewItem::new(Origin::Instapaper, Residence::Instapaper, at(3_000))
        };
        let id = store(&connection, &bare)?;
        let walnut = bookmark(500);
        let cherry = NewItem {
            url: text("https://example.net/moved"),
            title: text("A cherry desk"),
            author: text("Rui Costa"),
            description: text("A new summary"),
            image_url: text("https://example.net/cherry.jpg"),
            folder_id: None,
            archived: false,
            liked: false,
            progress: progress(0.5, 600),
            saved_at: at(2_000),
            published_at: Some(at(950)),
            ..bookmark(500)
        };
        let back = NewItem {
            progress: progress(0.1, 700),
            ..walnut.clone()
        };
        // Filled in, changed, and changed back: each field goes both ways.
        for (new, domain, word, seen) in [
            (walnut, "www.example.org", "walnut", 0.25),
            (cherry, "example.net", "cherry", 0.5),
            // The place went back, and what was seen stayed.
            (back, "www.example.org", "walnut", 0.5),
        ] {
            assert_eq!(upsert(&connection, &new)?, (id, Upserted::Updated));
            let expected = Item {
                id,
                origin: new.origin,
                residence: new.residence,
                remote_id: new.remote_id,
                url: new.url,
                domain: text(domain),
                title: new.title,
                author: new.author,
                description: new.description,
                image_url: new.image_url,
                folder_id: new.folder_id,
                archived: new.archived,
                liked: new.liked,
                progress: new.progress,
                saved_at: new.saved_at,
                published_at: new.published_at,
                seen: Some(seen),
            };
            assert_eq!(get(&connection, id)?, expected);
            assert_eq!(search(&connection, "walnut OR cherry")?, [id]);
            assert_eq!(search(&connection, word)?, [id]);
            check_index(&connection)?;
        }
        Ok(())
    }

    #[test]
    fn a_new_url_without_a_host_leaves_no_domain() -> TestResult {
        let connection = library()?;
        let id = store(&connection, &bookmark(500))?;
        let moved = NewItem {
            url: text("mailto:someone@example.org"),
            ..bookmark(500)
        };
        assert_eq!(upsert(&connection, &moved)?, (id, Upserted::Updated));
        let item = get(&connection, id)?;
        assert_eq!((item.url, item.domain), (moved.url, None));
        Ok(check_index(&connection)?)
    }

    #[test]
    fn an_upsert_keeps_the_text_the_tags_and_the_queue() -> TestResult {
        let connection = library()?;
        let id = store(&connection, &bookmark(500))?;
        put_tag(&connection, id, RUST)?;
        put_text(&connection, id, "Sanded by hand", false)?;
        connection.execute(
            "INSERT INTO outbox (item_id, remote_id, action, created_at)
             VALUES (?1, 500, 'like', 0)",
            [id],
        )?;
        let before = snapshot(&connection)?;

        let changed = NewItem {
            title: text("A cherry desk"),
            ..bookmark(500)
        };
        assert_eq!(upsert(&connection, &changed)?, (id, Upserted::Updated));
        // The tags, the content and the outbox.
        assert_eq!(snapshot(&connection)?[1..], before[1..]);
        assert_eq!(search(&connection, "sanded AND rust AND cherry")?, [id]);
        Ok(check_index(&connection)?)
    }

    #[test]
    fn what_a_bookmark_lacks_erases_nothing() -> TestResult {
        let connection = library()?;
        let id = store(&connection, &bookmark(500))?;
        let before = get(&connection, id)?;
        let bare = NewItem {
            url: None,
            title: None,
            author: None,
            description: None,
            image_url: None,
            progress: None,
            published_at: None,
            ..bookmark(500)
        };
        assert_eq!(upsert(&connection, &bare)?, (id, Upserted::Unchanged));
        assert_eq!(get(&connection, id)?, before);
        Ok(())
    }

    #[test]
    fn an_item_saved_here_keeps_its_origin_when_its_bookmark_comes() -> TestResult {
        let connection = library()?;
        let id = store(
            &connection,
            &NewItem {
                origin: Origin::Url,
                ..bookmark(500)
            },
        )?;
        upsert(&connection, &bookmark(500))?;
        assert_eq!(get(&connection, id)?.origin, Origin::Url);
        Ok(())
    }

    #[test]
    fn the_newer_progress_wins_an_upsert() -> TestResult {
        let connection = library()?;
        for (remote_id, stored, incoming, kept) in [
            (1, progress(0.5, 10), progress(0.2, 9), progress(0.5, 10)),
            (2, progress(0.5, 10), progress(0.2, 10), progress(0.5, 10)),
            (3, progress(0.5, 10), progress(0.2, 11), progress(0.2, 11)),
            (4, progress(0.5, 10), None, progress(0.5, 10)),
            (5, None, progress(0.2, 9), progress(0.2, 9)),
            (6, None, None, None),
        ] {
            let item = |progress| NewItem {
                progress,
                ..bookmark(remote_id)
            };
            let id = store(&connection, &item(stored))?;
            store(&connection, &item(incoming))?;
            assert_eq!(get(&connection, id)?.progress, kept, "case {remote_id}");
        }
        Ok(())
    }

    #[test]
    fn an_item_on_instapaper_only_goes_into_a_folder_of_instapaper() -> TestResult {
        let connection = library()?;
        let into = |folder, item: NewItem| NewItem {
            folder_id: Some(folder),
            ..item
        };
        let before = snapshot(&connection)?;
        for item in [
            into(LOCAL_FOLDER, bookmark(500)),
            // Saved here with the switch on, not pushed yet.
            into(
                LOCAL_FOLDER,
                NewItem {
                    remote_id: None,
                    ..bookmark(0)
                },
            ),
        ] {
            assert_eq!(
                upsert(&connection, &item).unwrap_err(),
                LibraryError::LocalFolder,
            );
        }
        assert_eq!(snapshot(&connection)?, before);

        // Nor does an update take it there.
        let id = store(&connection, &bookmark(500))?;
        let moved = into(LOCAL_FOLDER, bookmark(500));
        assert_eq!(
            upsert(&connection, &moved).unwrap_err(),
            LibraryError::LocalFolder
        );
        assert_eq!(get(&connection, id)?.folder_id, Some(REMOTE_FOLDER));

        // A folder created offline is already Instapaper's.
        assert_eq!(
            store(&connection, &into(UNPUSHED_FOLDER, bookmark(500)))?,
            id
        );
        assert_eq!(get(&connection, id)?.folder_id, Some(UNPUSHED_FOLDER));

        // An item only in Lectern goes into either.
        for folder in [LOCAL_FOLDER, REMOTE_FOLDER] {
            let item = into(folder, saved_url("https://example.org/", 0));
            let id = store(&connection, &item)?;
            assert_eq!(get(&connection, id)?.folder_id, Some(folder));
        }
        Ok(())
    }

    #[test]
    fn a_folder_that_is_not_there_is_not_found() -> TestResult {
        let connection = library()?;
        let item = NewItem {
            folder_id: Some(FolderId(99)),
            ..saved_url("https://example.org/", 0)
        };
        assert_eq!(
            upsert(&connection, &item).unwrap_err(),
            LibraryError::NotFound
        );
        Ok(())
    }

    #[test]
    fn an_item_the_schema_refuses_changes_nothing() -> TestResult {
        let connection = library()?;
        store(&connection, &bookmark(500))?;
        let before = snapshot(&connection)?;
        for refused in [
            // Only an item on Instapaper has a bookmark.
            NewItem {
                residence: Residence::Local,
                folder_id: Some(LOCAL_FOLDER),
                ..bookmark(500)
            },
            NewItem {
                progress: progress(1.5, 600),
                ..bookmark(500)
            },
            NewItem {
                progress: progress(f64::NAN, 600),
                ..bookmark(501)
            },
        ] {
            assert_eq!(
                upsert(&connection, &refused).unwrap_err(),
                LibraryError::Statement
            );
        }
        assert_eq!(snapshot(&connection)?, before);
        Ok(())
    }

    #[tokio::test]
    async fn a_page_that_fails_leaves_nothing_of_it() -> TestResult {
        let library = Library::open_in_memory().await?;
        let page = [
            NewItem {
                folder_id: None,
                ..bookmark(500)
            },
            NewItem {
                folder_id: Some(FolderId(99)),
                ..bookmark(501)
            },
        ];
        let failed = library
            .call(move |connection| {
                let transaction = connection.transaction()?;
                for item in &page {
                    upsert(&transaction, item)?;
                }
                Ok(transaction.commit()?)
            })
            .await;
        assert_eq!(failed.unwrap_err(), LibraryError::NotFound);
        let first = library
            .call(|connection| find_by_remote_id(connection, BookmarkId(500)))
            .await?;
        assert_eq!(first, None);
        Ok(())
    }

    // --- Find by URL ---------------------------------------------------------

    #[test]
    fn finding_a_url_uses_its_index() -> TestResult {
        let plan = plan(&library()?, &by_url(), ["https://example.org/"])?;
        assert!(
            plan.contains("SEARCH items USING INDEX items_by_url"),
            "{plan}"
        );
        Ok(())
    }

    #[test]
    fn a_saved_url_is_found() -> TestResult {
        let connection = library()?;
        let id = store(&connection, &saved_url("https://example.org/a", 1))?;
        store(&connection, &saved_url("https://example.org/b", 2))?;
        let found = find_by_url(&connection, "https://example.org/a")?;
        assert_eq!(found, Some(get(&connection, id)?));
        assert_eq!(find_by_url(&connection, "https://example.org/")?, None);
        Ok(())
    }

    #[test]
    fn every_origin_but_a_document_is_found() -> TestResult {
        for origin in [Origin::Instapaper, Origin::Url, Origin::Feed, Origin::Book] {
            let connection = library()?;
            let item = NewItem {
                origin,
                ..saved_url("https://example.org/a", 1)
            };
            let id = store(&connection, &item)?;
            let found = find_by_url(&connection, "https://example.org/a")?;
            assert_eq!(found.map(|item| item.id), Some(id), "{origin:?}");
        }
        Ok(())
    }

    #[test]
    fn a_document_is_never_found_by_its_url() -> TestResult {
        let connection = library()?;
        let url = "https://example.org/a";
        for residence in [Residence::Local, Residence::Instapaper] {
            let document = NewItem {
                origin: Origin::Document,
                residence,
                ..saved_url(url, 1)
            };
            store(&connection, &document)?;
        }
        assert_eq!(find_by_url(&connection, url)?, None);

        let id = store(&connection, &saved_url(url, 2))?;
        assert_eq!(find_by_url(&connection, url)?.map(|item| item.id), Some(id));
        Ok(())
    }

    #[test]
    fn of_two_items_with_a_url_the_bookmark_is_found() -> TestResult {
        let connection = library()?;
        let url = "https://example.org/a";
        // A save not yet pushed, then the bookmark that the pull brought.
        let waiting = NewItem {
            residence: Residence::Instapaper,
            ..saved_url(url, 1)
        };
        let first = store(&connection, &waiting)?;
        store(&connection, &waiting)?;
        assert_eq!(
            find_by_url(&connection, url)?.map(|item| item.id),
            Some(first)
        );
        let pulled = store(
            &connection,
            &NewItem {
                url: text(url),
                ..bookmark(500)
            },
        )?;
        assert_eq!(
            find_by_url(&connection, url)?.map(|item| item.id),
            Some(pulled)
        );
        Ok(())
    }

    // --- Lists ---------------------------------------------------------------

    /// The ids of a page.
    fn ids(items: &[Item]) -> Vec<ItemId> {
        items.iter().map(|item| item.id).collect()
    }

    /// The ids of every item of `view`, in pages of `limit`. A cursor that
    /// does not move on fails here, instead of turning pages forever.
    fn walk(
        connection: &Connection,
        view: View,
        limit: u32,
    ) -> Result<Vec<Vec<ItemId>>, LibraryError> {
        let mut pages = Vec::new();
        let mut after = None;
        for _ in 0..20 {
            let page = list(connection, view, after, limit)?;
            let Some(last) = page.last() else {
                return Ok(pages);
            };
            after = Some(Cursor::from(last));
            pages.push(ids(&page));
        }
        panic!("the pages of {view:?} never end");
    }

    const VIEWS: [View; 5] = [
        View::Inbox,
        View::Liked,
        View::Archive,
        View::Folder(REMOTE_FOLDER),
        View::Tag(RUST),
    ];

    #[test]
    fn each_view_lists_its_items_newest_first() -> TestResult {
        let connection = library()?;
        let item = |remote_id, second, archived, liked, folder_id| NewItem {
            saved_at: at(second),
            archived,
            liked,
            folder_id,
            ..bookmark(remote_id)
        };
        // Stored out of order, so that the ids say nothing.
        let middle = store(&connection, &item(1, 20, false, true, None))?;
        // As Instapaper may send one: archived, and still in a folder.
        let newest = store(&connection, &item(2, 30, true, false, Some(REMOTE_FOLDER)))?;
        let oldest = store(&connection, &item(3, 10, false, false, Some(REMOTE_FOLDER)))?;
        let liked = store(&connection, &item(4, 15, true, true, None))?;
        let filed = store(&connection, &item(5, 25, false, true, Some(REMOTE_FOLDER)))?;
        let plain = store(&connection, &item(6, 12, false, false, None))?;
        for (item, tag) in [
            (oldest, RUST),
            (liked, RUST),
            (liked, GNOME),
            (newest, GNOME),
        ] {
            put_tag(&connection, item, tag)?;
        }

        for (view, expected) in [
            (View::Inbox, vec![middle, plain]),
            (View::Liked, vec![filed, middle, liked]),
            (View::Archive, vec![newest, liked]),
            (View::Folder(REMOTE_FOLDER), vec![newest, filed, oldest]),
            (View::Folder(LOCAL_FOLDER), vec![]),
            (View::Tag(RUST), vec![liked, oldest]),
            (View::Tag(GNOME), vec![newest, liked]),
        ] {
            let items = list(&connection, view, None, 10)?;
            assert_eq!(ids(&items), expected, "{view:?}");
            for item in items {
                assert_eq!(item, get(&connection, item.id)?);
            }
        }
        Ok(())
    }

    /// Stores an item of `view`, a favorite with the tag whatever the view.
    fn put_in(
        connection: &Connection,
        view: View,
        remote_id: i64,
        second: i64,
    ) -> Result<ItemId, LibraryError> {
        let item = NewItem {
            saved_at: at(second),
            archived: view == View::Archive,
            folder_id: match view {
                View::Folder(folder) => Some(folder),
                _ => None,
            },
            ..bookmark(remote_id)
        };
        let id = store(connection, &item)?;
        put_tag(connection, id, RUST)?;
        Ok(id)
    }

    /// Seven items of `view`, five of them saved in the same second.
    fn same_second(connection: &Connection, view: View) -> Result<Vec<ItemId>, LibraryError> {
        [40, 20, 20, 20, 20, 20, 10]
            .into_iter()
            .zip(1..)
            .map(|(second, remote_id)| put_in(connection, view, remote_id, second))
            .collect()
    }

    #[test]
    fn pages_hold_each_item_once_when_they_share_a_second() -> TestResult {
        for view in VIEWS {
            let connection = library()?;
            let stored = same_second(&connection, view)?;
            let mut expected = stored.clone();
            // The newest stays first and the oldest last; between them, the
            // last stored comes first.
            expected[1..6].reverse();

            for limit in [1, 2, 3, 5, 7, 100] {
                let pages = walk(&connection, view, limit)?;
                assert_eq!(pages.concat(), expected, "{view:?}, {limit} a page");
                let full = usize::try_from(limit)?;
                assert!(pages.iter().rev().skip(1).all(|page| page.len() == full));
            }
        }
        Ok(())
    }

    #[test]
    fn a_change_between_two_pages_neither_repeats_nor_hides_an_item() -> TestResult {
        for view in VIEWS {
            let connection = library()?;
            let stored = same_second(&connection, view)?;
            let first = list(&connection, view, None, 3)?;
            assert_eq!(ids(&first), [stored[0], stored[5], stored[4]]);

            // One of that page leaves, the last of it too, and a newer one
            // comes in.
            for id in [stored[0], stored[4]] {
                connection.execute("DELETE FROM items WHERE id = ?1", [id])?;
            }
            put_in(&connection, view, 8, 50)?;

            let after = first.last().map(Cursor::from);
            let second = list(&connection, view, after, 10)?;
            assert_eq!(
                ids(&second),
                [stored[3], stored[2], stored[1], stored[6]],
                "{view:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn every_list_uses_an_index() -> TestResult {
        let connection = library()?;
        // A page begins at its place in the index (`saved_at<?`) and reads
        // it in the order of the list. Only a tag sorts, its own items alone.
        let by_place =
            "SEARCH items USING INDEX items_by_place (folder_id=? AND archived=? AND saved_at<?)";
        let by_saved_at = "SEARCH items USING INDEX items_by_saved_at (saved_at<?)";
        let by_folder = "SEARCH items USING INDEX items_by_folder (folder_id=? AND saved_at<?)";
        let by_tag = "SEARCH items USING INTEGER PRIMARY KEY (rowid=?)
LIST SUBQUERY 1
SEARCH item_tags USING COVERING INDEX item_tags_by_tag (tag_id=?)
USE TEMP B-TREE FOR ORDER BY";
        for (view, expected) in [
            (View::Inbox, by_place),
            (View::Liked, by_saved_at),
            (View::Archive, by_saved_at),
            (View::Folder(REMOTE_FOLDER), by_folder),
            (View::Tag(RUST), by_tag),
        ] {
            let (filter, argument) = filter(view);
            let plan = plan(&connection, &page(filter), [argument, 0, 0, 10])?;
            assert_eq!(plan, expected, "{view:?}");
        }
        Ok(())
    }

    #[test]
    fn a_count_is_the_size_of_the_whole_list() -> TestResult {
        let connection = library()?;
        for view in VIEWS {
            assert_eq!(count(&connection, view)?, 0, "{view:?}");
        }
        let store = |archived, liked, folder_id, tags: &[TagId], remote_id| {
            let item = NewItem {
                folder_id,
                archived,
                liked,
                ..bookmark(remote_id)
            };
            let id = store(&connection, &item)?;
            for tag in tags {
                put_tag(&connection, id, *tag)?;
            }
            Ok::<_, LibraryError>(id)
        };
        // A different number in each view; the fifth is in two places, as
        // Instapaper may send one.
        store(false, true, Some(REMOTE_FOLDER), &[RUST, GNOME], 1)?;
        store(false, true, Some(REMOTE_FOLDER), &[RUST], 2)?;
        store(false, true, Some(REMOTE_FOLDER), &[RUST], 3)?;
        store(false, true, Some(REMOTE_FOLDER), &[RUST], 4)?;
        store(true, true, Some(REMOTE_FOLDER), &[], 5)?;
        store(true, true, None, &[], 6)?;
        let last = store(true, true, None, &[], 7)?;
        for remote_id in 8..14 {
            store(false, false, None, &[], remote_id)?;
        }
        for (view, expected) in [
            (View::Inbox, 6),
            (View::Liked, 7),
            (View::Archive, 3),
            (View::Folder(REMOTE_FOLDER), 5),
            (View::Folder(LOCAL_FOLDER), 0),
            (View::Tag(RUST), 4),
            (View::Tag(GNOME), 1),
            (View::Tag(TagId(99)), 0),
        ] {
            assert_eq!(count(&connection, view)?, expected, "{view:?}");
            let listed = walk(&connection, view, 3)?.concat().len();
            assert_eq!(expected, u64::try_from(listed)?, "{view:?}");
        }
        delete(&connection, last)?;
        assert_eq!(count(&connection, View::Archive)?, 2);
        Ok(())
    }

    #[test]
    fn a_count_reads_no_more_than_it_needs() -> TestResult {
        let connection = library()?;
        let by_place =
            "SEARCH items USING COVERING INDEX items_by_place (folder_id=? AND archived=?)";
        // Nothing begins with these two: the one reads every place, in the
        // index, and the other every item, once and unsorted.
        let every_place = "SCAN items USING COVERING INDEX items_by_place";
        let every_item = "SCAN items";
        let by_folder = "SEARCH items USING COVERING INDEX items_by_folder (folder_id=?)";
        let by_tag = "SEARCH items USING INTEGER PRIMARY KEY (rowid=?)
LIST SUBQUERY 1
SEARCH item_tags USING COVERING INDEX item_tags_by_tag (tag_id=?)";
        for (view, expected) in [
            (View::Inbox, by_place),
            (View::Liked, every_item),
            (View::Archive, every_place),
            (View::Folder(REMOTE_FOLDER), by_folder),
            (View::Tag(RUST), by_tag),
        ] {
            let (filter, argument) = filter(view);
            let plan = plan(&connection, &total(filter), [argument])?;
            assert_eq!(plan, expected, "{view:?}");
        }
        Ok(())
    }

    // --- Changes -------------------------------------------------------------

    /// Stores `item`, makes `change` to it, then checks that only what
    /// `expect` does to it changed.
    fn check_change(
        item: &NewItem,
        change: impl FnOnce(&Connection, ItemId) -> Result<(), LibraryError>,
        expect: impl FnOnce(&mut Item),
    ) -> TestResult {
        let connection = library()?;
        let id = store(&connection, item)?;
        let other = store(&connection, &bookmark(501))?;
        let (mut expected, untouched) = (get(&connection, id)?, get(&connection, other)?);
        change(&connection, id)?;
        expect(&mut expected);
        assert_eq!(get(&connection, id)?, expected);
        assert_eq!(get(&connection, other)?, untouched);
        Ok(check_index(&connection)?)
    }

    #[test]
    fn liking_goes_both_ways() -> TestResult {
        for (before, after) in [(false, true), (true, false), (true, true), (false, false)] {
            let liked = NewItem {
                liked: before,
                ..bookmark(500)
            };
            check_change(
                &liked,
                |connection, id| set_liked(connection, id, after),
                |item| item.liked = after,
            )?;
        }
        Ok(())
    }

    const INBOX: Place = Place {
        archived: false,
        folder_id: None,
    };
    const ARCHIVE: Place = Place {
        archived: true,
        folder_id: None,
    };

    fn folder(id: FolderId) -> Place {
        Place {
            archived: false,
            folder_id: Some(id),
        }
    }

    /// Each place of an item, and the two at once that Instapaper may send.
    fn places() -> [Place; 4] {
        let both = Place {
            archived: true,
            folder_id: Some(REMOTE_FOLDER),
        };
        [INBOX, folder(REMOTE_FOLDER), ARCHIVE, both]
    }

    /// `item` in `place`.
    fn placed(place: Place, item: NewItem) -> NewItem {
        NewItem {
            archived: place.archived,
            folder_id: place.folder_id,
            ..item
        }
    }

    /// Wherever it was, the item ends in one place (DEC-060), still liked and
    /// with everything else it had; and the answer of the move undoes it.
    #[test]
    fn a_move_leaves_the_item_in_one_place_and_can_be_undone() -> TestResult {
        type Move = fn(&Connection, ItemId) -> Result<Place, LibraryError>;
        let moves: [(Move, Place); 5] = [
            (|library, id| set_archived(library, id, true), ARCHIVE),
            (|library, id| set_archived(library, id, false), INBOX),
            (
                |library, id| set_folder(library, id, Some(REMOTE_FOLDER)),
                folder(REMOTE_FOLDER),
            ),
            (
                |library, id| set_folder(library, id, Some(OTHER_REMOTE_FOLDER)),
                folder(OTHER_REMOTE_FOLDER),
            ),
            (|library, id| set_folder(library, id, None), INBOX),
        ];
        for (before, (change, after)) in places()
            .into_iter()
            .flat_map(|before| moves.map(|change| (before, change)))
        {
            let item = placed(before, bookmark(500));
            check_change(
                &item,
                |connection, id| {
                    assert_eq!(change(connection, id)?, before);
                    Ok(())
                },
                |item| {
                    item.archived = after.archived;
                    item.folder_id = after.folder_id;
                },
            )?;
            check_change(
                &item,
                |connection, id| {
                    let left = change(connection, id)?;
                    assert_eq!(set_place(connection, id, left)?, after);
                    Ok(())
                },
                |_| {},
            )?;
        }
        Ok(())
    }

    #[test]
    fn the_position_of_the_reader_replaces_the_stored_one() -> TestResult {
        // Later, at the same time, and earlier, as after the clock went back.
        for second in [700, 500, 400] {
            let read = Progress {
                percentage: 0.75,
                timestamp: at(second),
            };
            for stored in [progress(0.9, 500), None] {
                let item = NewItem {
                    progress: stored,
                    ..bookmark(500)
                };
                check_change(
                    &item,
                    |connection, id| set_progress(connection, id, read),
                    |item| {
                        item.progress = Some(read);
                        // What was seen is never behind the place.
                        item.seen = Some(item.seen.map_or(0.75, |seen| seen.max(0.75)));
                    },
                )?;
            }
        }
        Ok(())
    }

    #[test]
    fn what_was_seen_goes_with_a_place_that_goes_further_and_stays_when_it_goes_back() -> TestResult
    {
        let connection = library()?;
        let new = |place| NewItem {
            progress: place,
            ..bookmark(500)
        };
        let id = store(&connection, &new(None))?;
        assert_eq!(get(&connection, id)?.seen, None);
        // What comes from Instapaper has only the place.
        for (place, second, seen) in [
            (0.2, 600, 0.2),
            (0.5, 601, 0.5),
            (0.3, 602, 0.5),
            (0.9, 603, 0.9),
        ] {
            upsert(&connection, &new(progress(place, second)))?;
            let item = get(&connection, id)?;
            assert_eq!(item.progress, progress(place, second), "place {place}");
            assert_eq!(item.seen, Some(seen), "place {place}");
        }
        // The reader's own place does as much.
        let read = |percentage, second| Progress {
            percentage,
            timestamp: at(second),
        };
        set_progress(&connection, id, read(0.95, 700))?;
        assert_eq!(get(&connection, id)?.seen, Some(0.95));
        set_progress(&connection, id, read(0.1, 701))?;
        assert_eq!(get(&connection, id)?.seen, Some(0.95));
        // A new item comes with its place as far as it has been seen.
        let other = store(
            &connection,
            &NewItem {
                progress: progress(0.4, 5),
                ..bookmark(501)
            },
        )?;
        assert_eq!(get(&connection, other)?.seen, Some(0.4));
        Ok(())
    }

    #[test]
    fn a_finished_article_begun_again_elsewhere_is_no_longer_finished() -> TestResult {
        let connection = library()?;
        let new = |place| NewItem {
            progress: place,
            ..bookmark(500)
        };
        let id = store(&connection, &new(progress(1.0, 100)))?;
        assert_eq!(get(&connection, id)?.seen, Some(1.0));
        // An older place, or one of the same second, is not newer: it stays
        // finished.
        for second in [99, 100] {
            upsert(&connection, &new(progress(0.05, second)))?;
            let item = get(&connection, id)?;
            assert_eq!(item.progress, progress(1.0, 100), "second {second}");
            assert_eq!(item.seen, Some(1.0), "second {second}");
        }
        // A newer one that is not lower, or that says nothing, does not
        // begin it again.
        upsert(&connection, &new(None))?;
        assert_eq!(get(&connection, id)?.seen, Some(1.0));
        // A newer, lower one does.
        upsert(&connection, &new(progress(0.05, 101)))?;
        let item = get(&connection, id)?;
        assert_eq!(item.progress, progress(0.05, 101));
        assert_eq!(item.seen, Some(0.05));
        // And it is the rule of a place that goes back only for the finished:
        // from 0.5 to 0.3 what was seen stays.
        upsert(&connection, &new(progress(0.5, 102)))?;
        upsert(&connection, &new(progress(0.3, 103)))?;
        assert_eq!(get(&connection, id)?.seen, Some(0.5));
        Ok(())
    }

    #[test]
    fn a_finished_article_that_the_reader_begins_again_is_no_longer_finished() -> TestResult {
        let connection = library()?;
        let id = store(&connection, &bookmark(500))?;
        let read = |percentage, second| Progress {
            percentage,
            timestamp: at(second),
        };
        set_progress(&connection, id, read(1.0, 10))?;
        assert_eq!(get(&connection, id)?.seen, Some(1.0));
        set_progress(&connection, id, read(0.0, 11))?;
        assert_eq!(get(&connection, id)?.seen, Some(0.0));
        // Not finished: what was seen stays when the place goes back.
        set_progress(&connection, id, read(0.8, 12))?;
        set_progress(&connection, id, read(0.2, 13))?;
        assert_eq!(get(&connection, id)?.seen, Some(0.8));
        Ok(())
    }

    #[test]
    fn what_was_seen_goes_back_with_the_reader_but_never_behind_the_place() -> TestResult {
        let connection = library()?;
        let id = store(
            &connection,
            &NewItem {
                progress: progress(0.4, 5),
                ..bookmark(500)
            },
        )?;
        for (seen, expected) in [(0.7, 0.7), (0.5, 0.5), (0.1, 0.4), (0.0, 0.4), (1.0, 1.0)] {
            set_seen(&connection, id, seen)?;
            assert_eq!(get(&connection, id)?.seen, Some(expected), "{seen}");
            assert_eq!(get(&connection, id)?.progress, progress(0.4, 5));
        }
        // An item that was never read has no place to hold it back.
        let fresh = store(
            &connection,
            &NewItem {
                progress: None,
                ..bookmark(501)
            },
        )?;
        set_seen(&connection, fresh, 0.3)?;
        assert_eq!(get(&connection, fresh)?.seen, Some(0.3));
        assert_eq!(get(&connection, fresh)?.progress, None);
        for refused in [f64::NAN, 1.5, -0.1, f64::INFINITY] {
            assert_eq!(
                set_seen(&connection, id, refused),
                Err(LibraryError::Statement)
            );
        }
        assert_eq!(get(&connection, id)?.seen, Some(1.0));
        assert_eq!(
            set_seen(&connection, ItemId(99), 0.5),
            Err(LibraryError::NotFound)
        );
        Ok(())
    }

    #[test]
    fn a_restored_item_keeps_what_was_seen() -> TestResult {
        let connection = library()?;
        let id = store(
            &connection,
            &NewItem {
                progress: progress(0.4, 5),
                ..bookmark(500)
            },
        )?;
        set_seen(&connection, id, 0.8)?;
        let before = get(&connection, id)?;
        delete(&connection, id)?;
        restore(&connection, &before)?;
        assert_eq!(get(&connection, id)?, before);
        assert_eq!(get(&connection, id)?.seen, Some(0.8));
        Ok(())
    }

    #[test]
    fn where_an_item_lives_changes_nothing_else() -> TestResult {
        check_change(&bookmark(500), set_local_only, |item| {
            item.residence = Residence::Local;
            item.remote_id = None;
        })?;
        let local = NewItem {
            residence: Residence::Local,
            remote_id: None,
            ..bookmark(500)
        };
        check_change(
            &local,
            |connection, id| set_on_instapaper(connection, id, Some(BookmarkId(500))),
            |item| {
                item.residence = Residence::Instapaper;
                item.remote_id = Some(BookmarkId(500));
            },
        )
    }

    #[test]
    fn the_details_change_only_where_they_are_given() -> TestResult {
        check_change(
            &bookmark(500),
            |connection, id| {
                let details = Details {
                    title: text("A cherry desk"),
                    ..Details::default()
                };
                set_details(connection, id, &details)?;
                assert_eq!(search(connection, "cherry")?, [id]);
                Ok(())
            },
            |item| item.title = text("A cherry desk"),
        )?;
        // A URL saved a moment ago, before its extraction.
        for item in [bookmark(500), saved_url("https://example.org/", 0)] {
            check_change(
                &item,
                |connection, id| {
                    let details = Details {
                        title: None,
                        author: text("Rui Costa"),
                        description: text("A new summary"),
                        image_url: text("https://example.net/cherry.jpg"),
                        published_at: Some(at(950)),
                    };
                    set_details(connection, id, &details)
                },
                |item| {
                    item.author = text("Rui Costa");
                    item.description = text("A new summary");
                    item.image_url = text("https://example.net/cherry.jpg");
                    item.published_at = Some(at(950));
                },
            )?;
        }
        check_change(
            &saved_url("https://example.org/", 0),
            |connection, id| {
                let details = Details {
                    title: text("A cherry desk"),
                    ..Details::default()
                };
                set_details(connection, id, &details)
            },
            |item| item.title = text("A cherry desk"),
        )
    }

    #[test]
    fn a_move_into_a_folder_follows_where_the_item_lives() -> TestResult {
        let connection = library()?;
        let remote = store(&connection, &bookmark(500))?;
        let local = store(&connection, &saved_url("https://example.org/", 0))?;

        for archived in [false, true] {
            let place = Place {
                archived,
                folder_id: Some(LOCAL_FOLDER),
            };
            assert_eq!(
                set_place(&connection, remote, place).unwrap_err(),
                LibraryError::LocalFolder
            );
        }
        assert_eq!(
            set_folder(&connection, remote, Some(LOCAL_FOLDER)).unwrap_err(),
            LibraryError::LocalFolder
        );
        // It stays where it was, archived and in its folder.
        assert_eq!(Place::from(&get(&connection, remote)?), places()[3]);
        for folder in [LOCAL_FOLDER, REMOTE_FOLDER] {
            set_folder(&connection, local, Some(folder))?;
            assert_eq!(get(&connection, local)?.folder_id, Some(folder));
        }
        assert_eq!(
            set_folder(&connection, local, Some(FolderId(99))).unwrap_err(),
            LibraryError::NotFound
        );
        Ok(())
    }

    #[test]
    fn an_item_gets_its_bookmark_and_keeps_it() -> TestResult {
        let connection = library()?;
        let id = store(&connection, &saved_url("https://example.org/", 0))?;
        let lives = |item: Item| (item.residence, item.remote_id);

        // Saved with the switch on: on Instapaper, with no id yet.
        set_on_instapaper(&connection, id, None)?;
        assert_eq!(lives(get(&connection, id)?), (Residence::Instapaper, None));
        let with_bookmark = (Residence::Instapaper, Some(BookmarkId(500)));
        set_on_instapaper(&connection, id, Some(BookmarkId(500)))?;
        assert_eq!(lives(get(&connection, id)?), with_bookmark);
        // Saying again that it lives there does not lose the id.
        set_on_instapaper(&connection, id, None)?;
        assert_eq!(lives(get(&connection, id)?), with_bookmark);

        set_local_only(&connection, id)?;
        assert_eq!(lives(get(&connection, id)?), (Residence::Local, None));
        Ok(())
    }

    #[test]
    fn an_item_is_not_given_another_bookmark() -> TestResult {
        let connection = library()?;
        let id = store(&connection, &bookmark(500))?;
        store(&connection, &bookmark(501))?;
        let before = snapshot(&connection)?;
        // One that nobody has, and one of another item.
        for other in [502, 501] {
            assert_eq!(
                set_on_instapaper(&connection, id, Some(BookmarkId(other))).unwrap_err(),
                LibraryError::Statement
            );
        }
        // The same one again changes nothing.
        set_on_instapaper(&connection, id, Some(BookmarkId(500)))?;
        assert_eq!(snapshot(&connection)?, before);

        // Only an item that left Instapaper takes another.
        set_local_only(&connection, id)?;
        set_on_instapaper(&connection, id, Some(BookmarkId(502)))?;
        assert_eq!(get(&connection, id)?.remote_id, Some(BookmarkId(502)));
        Ok(())
    }

    #[test]
    fn a_bookmark_belongs_to_one_item() -> TestResult {
        let connection = library()?;
        let first = store(&connection, &bookmark(500))?;
        let second = store(&connection, &saved_url("https://example.org/", 0))?;
        let before = snapshot(&connection)?;
        assert_eq!(
            set_on_instapaper(&connection, second, Some(BookmarkId(500))).unwrap_err(),
            LibraryError::Duplicate
        );
        assert_eq!(snapshot(&connection)?, before);
        assert_eq!(
            find_by_remote_id(&connection, BookmarkId(500))?.map(|item| item.id),
            Some(first)
        );
        Ok(())
    }

    #[test]
    fn an_item_in_a_local_folder_does_not_go_to_instapaper() -> TestResult {
        let connection = library()?;
        let item = NewItem {
            folder_id: Some(LOCAL_FOLDER),
            ..saved_url("https://example.org/", 0)
        };
        let id = store(&connection, &item)?;
        let before = snapshot(&connection)?;
        for remote_id in [None, Some(BookmarkId(500))] {
            assert_eq!(
                set_on_instapaper(&connection, id, remote_id).unwrap_err(),
                LibraryError::LocalFolder
            );
        }
        assert_eq!(snapshot(&connection)?, before);

        set_folder(&connection, id, Some(REMOTE_FOLDER))?;
        set_on_instapaper(&connection, id, Some(BookmarkId(500)))?;
        assert_eq!(get(&connection, id)?.folder_id, Some(REMOTE_FOLDER));
        Ok(())
    }

    #[test]
    fn a_deleted_item_takes_its_tags_and_text_but_not_its_queue() -> TestResult {
        let connection = library()?;
        let id = store(&connection, &bookmark(500))?;
        let other = store(&connection, &bookmark(501))?;
        for item in [id, other] {
            put_tag(&connection, item, RUST)?;
            put_text(&connection, item, "Sanded by hand", false)?;
        }
        connection.execute(
            "INSERT INTO outbox (item_id, remote_id, action, created_at)
             VALUES (?1, 500, 'delete', 0)",
            [id],
        )?;

        delete(&connection, id)?;
        assert_eq!(get(&connection, id).unwrap_err(), LibraryError::NotFound);
        let left = vec![vec![Value::Integer(other.0)]];
        assert_eq!(rows(&connection, "SELECT item_id FROM item_tags")?, left);
        assert_eq!(rows(&connection, "SELECT item_id FROM content")?, left);
        assert_eq!(
            rows(&connection, "SELECT item_id, remote_id, action FROM outbox")?,
            [[
                Value::Null,
                Value::Integer(500),
                Value::Text("delete".to_owned())
            ]]
        );
        assert_eq!(search(&connection, "walnut OR sanded OR rust")?, [other]);
        Ok(check_index(&connection)?)
    }

    // --- Restoring -----------------------------------------------------------

    #[test]
    fn a_restored_item_is_the_one_that_was_deleted() -> TestResult {
        let connection = library()?;
        let items = [
            bookmark(500),
            NewItem::new(Origin::Document, Residence::Local, at(7)),
            NewItem {
                folder_id: Some(LOCAL_FOLDER),
                ..saved_url("https://example.org/only-here", 30)
            },
        ];
        for item in items {
            let id = store(&connection, &item)?;
            let before = get(&connection, id)?;
            delete(&connection, id)?;
            assert_eq!(get(&connection, id), Err(LibraryError::NotFound));
            restore(&connection, &before)?;
            assert_eq!(get(&connection, id)?, before);
        }
        Ok(())
    }

    #[test]
    fn the_id_of_a_deleted_item_is_never_taken_by_another() -> TestResult {
        let connection = library()?;
        let id = store(&connection, &bookmark(500))?;
        let before = get(&connection, id)?;
        delete(&connection, id)?;
        let next = store(&connection, &bookmark(501))?;
        let last = store(&connection, &saved_url("https://example.org/", 5))?;
        assert!(id < next && next < last);

        restore(&connection, &before)?;
        assert_eq!(get(&connection, id)?, before);
        assert_eq!(get(&connection, next)?.remote_id, Some(BookmarkId(501)));
        Ok(())
    }

    #[test]
    fn a_restored_item_is_found_by_the_search_again() -> TestResult {
        let connection = library()?;
        let id = store(&connection, &bookmark(500))?;
        put_tag(&connection, id, RUST)?;
        put_text(&connection, id, "Sanded by hand", false)?;
        let before = get(&connection, id)?;
        delete(&connection, id)?;
        assert_eq!(search(&connection, "walnut OR sanded OR rust")?, []);

        // The title and the domain are the item's; the text and the tags are
        // put back by the caller, and then the index follows.
        restore(&connection, &before)?;
        assert_eq!(search(&connection, "walnut")?, [id]);
        assert_eq!(search(&connection, "sanded OR rust")?, []);
        put_tag(&connection, id, RUST)?;
        put_text(&connection, id, "Sanded by hand", false)?;
        assert_eq!(search(&connection, "sanded")?, [id]);
        assert_eq!(search(&connection, "rust")?, [id]);
        Ok(check_index(&connection)?)
    }

    #[test]
    fn a_restore_never_writes_over_an_item() -> TestResult {
        let connection = library()?;
        let id = store(&connection, &bookmark(500))?;
        let other = store(&connection, &bookmark(501))?;
        for item in [id, other] {
            put_tag(&connection, item, RUST)?;
            put_text(&connection, item, "Sanded by hand", false)?;
        }
        connection.execute(
            "INSERT INTO outbox (item_id, remote_id, action, created_at)
             VALUES (?1, 500, 'like', 0)",
            [id],
        )?;
        let taken = get(&connection, id)?;
        let before = snapshot(&connection)?;
        let cases = [
            // The id is taken: it would replace the item, with its tags and text.
            Item {
                title: text("Another"),
                ..taken.clone()
            },
            // The bookmark is another item's.
            Item {
                id: ItemId(99),
                ..taken.clone()
            },
            Item {
                id: ItemId(99),
                remote_id: Some(BookmarkId(501)),
                ..taken
            },
        ];
        for item in cases {
            assert_eq!(restore(&connection, &item), Err(LibraryError::Duplicate));
            assert_eq!(snapshot(&connection)?, before);
        }
        Ok(check_index(&connection)?)
    }

    #[test]
    fn a_restored_item_goes_back_only_into_a_folder_that_can_have_it() -> TestResult {
        let connection = library()?;
        let id = store(&connection, &bookmark(500))?;
        let before = get(&connection, id)?;
        delete(&connection, id)?;
        let snapshot_before = snapshot(&connection)?;

        // The folder is gone, or it is only in Lectern.
        let gone = Item {
            folder_id: Some(FolderId(99)),
            ..before.clone()
        };
        assert_eq!(restore(&connection, &gone), Err(LibraryError::NotFound));
        let here = Item {
            folder_id: Some(LOCAL_FOLDER),
            ..before.clone()
        };
        assert_eq!(restore(&connection, &here), Err(LibraryError::LocalFolder));
        assert_eq!(snapshot(&connection)?, snapshot_before);

        // An item that only lives here may go into either.
        let local = Item {
            residence: Residence::Local,
            remote_id: None,
            ..here
        };
        restore(&connection, &local)?;
        assert_eq!(get(&connection, id)?, local);
        Ok(())
    }

    /// The items that matter to a change of account: two bookmarks, two
    /// articles never sent, and an article and a document only in Lectern,
    /// each with a tag and a text.
    fn some_of_each(connection: &Connection) -> Result<[ItemId; 6], Box<dyn std::error::Error>> {
        let items = [
            bookmark(500),
            NewItem {
                folder_id: None,
                archived: false,
                liked: false,
                ..bookmark(501)
            },
            NewItem {
                remote_id: None,
                origin: Origin::Url,
                folder_id: Some(UNPUSHED_FOLDER),
                ..bookmark(0)
            },
            NewItem {
                residence: Residence::Instapaper,
                ..saved_url("https://www.example.org/ash", 800)
            },
            NewItem {
                folder_id: Some(LOCAL_FOLDER),
                ..saved_url("https://www.example.org/oak", 700)
            },
            NewItem::new(Origin::Document, Residence::Local, at(600)),
        ];
        let mut ids = [ItemId(0); 6];
        for (id, item) in ids.iter_mut().zip(&items) {
            *id = store(connection, item)?;
            put_tag(connection, *id, RUST)?;
            put_text(connection, *id, "Sanded by hand", false)?;
        }
        Ok(ids)
    }

    #[test]
    fn only_bookmarks_count_as_on_instapaper() -> TestResult {
        let connection = library()?;
        assert_eq!(count_on_instapaper(&connection)?, 0);
        some_of_each(&connection)?;
        assert_eq!(count_on_instapaper(&connection)?, 2);
        Ok(())
    }

    #[test]
    fn detaching_deletes_the_bookmarks_and_keeps_the_rest_as_local() -> TestResult {
        let mut connection = library()?;
        let [first, second, kept @ ..] = some_of_each(&connection)?;
        let mut left = Vec::new();
        for id in kept {
            left.push(Item {
                residence: Residence::Local,
                ..get(&connection, id)?
            });
        }
        let folders = rows(&connection, "SELECT * FROM folders")?;

        let transaction = connection.transaction()?;
        detach_all(&transaction)?;
        transaction.commit()?;

        for id in [first, second] {
            assert_eq!(get(&connection, id).unwrap_err(), LibraryError::NotFound);
        }
        // The rest is as it was, but that the articles never sent are local,
        // and it has its tags and its texts.
        for item in left {
            assert_eq!(get(&connection, item.id)?, item);
        }
        let left = kept.map(|id| vec![Value::Integer(id.0)]);
        for table in ["item_tags", "content"] {
            let query = format!("SELECT item_id FROM {table} ORDER BY item_id");
            assert_eq!(rows(&connection, &query)?, left, "{table}");
        }
        assert_eq!(rows(&connection, "SELECT * FROM folders")?, folders);
        assert_eq!(search(&connection, "sanded")?, kept);
        Ok(check_index(&connection)?)
    }

    #[test]
    fn a_change_to_an_item_that_is_not_there_is_not_found() -> TestResult {
        let connection = library()?;
        let id = ItemId(99);
        let read = Progress {
            percentage: 0.5,
            timestamp: at(0),
        };
        for result in [
            set_archived(&connection, id, true).map(drop),
            set_liked(&connection, id, true),
            set_folder(&connection, id, None).map(drop),
            set_folder(&connection, id, Some(REMOTE_FOLDER)).map(drop),
            set_place(&connection, id, INBOX).map(drop),
            set_progress(&connection, id, read),
            set_details(&connection, id, &Details::default()),
            set_on_instapaper(&connection, id, None),
            set_local_only(&connection, id),
            delete(&connection, id),
        ] {
            assert_eq!(result.unwrap_err(), LibraryError::NotFound);
        }
        Ok(())
    }

    // --- Merge ---------------------------------------------------------------

    /// A URL saved here with the switch on, with no bookmark id yet, and
    /// every other field different from those of [`bookmark`].
    fn waiting() -> NewItem {
        NewItem {
            origin: Origin::Url,
            residence: Residence::Instapaper,
            remote_id: None,
            url: text("https://short.example/x"),
            title: text("Desk, the short link"),
            author: text("Someone"),
            description: text("What the page said"),
            image_url: text("https://short.example/x.jpg"),
            folder_id: None,
            archived: false,
            liked: false,
            progress: None,
            saved_at: at(3_000),
            published_at: Some(at(1)),
        }
    }

    /// Merges `duplicate` into `kept` in a transaction of its own.
    fn merged(
        connection: &mut Connection,
        duplicate: ItemId,
        kept: ItemId,
    ) -> Result<Item, LibraryError> {
        let mut transaction = connection.transaction()?;
        merge(&mut transaction, duplicate, kept)?;
        transaction.commit()?;
        get(connection, kept)
    }

    /// The item that comes out of merging `duplicate` into `kept`, once the
    /// duplicate is gone and the index is in step.
    fn merge_of(duplicate: &NewItem, kept: &NewItem) -> Result<Item, Box<dyn std::error::Error>> {
        let mut connection = library()?;
        let kept = store(&connection, kept)?;
        let duplicate = store(&connection, duplicate)?;
        let item = merged(&mut connection, duplicate, kept)?;
        assert_eq!(
            rows(&connection, "SELECT id FROM items")?,
            [[Value::Integer(kept.0)]]
        );
        check_index(&connection)?;
        Ok(item)
    }

    #[test]
    fn the_kept_item_says_what_the_article_is() -> TestResult {
        let item = merge_of(&waiting(), &bookmark(500))?;
        assert_eq!(item.remote_id, Some(BookmarkId(500)));
        assert_eq!(item.residence, Residence::Instapaper);
        assert_eq!(item.origin, Origin::Instapaper);
        let kept = bookmark(500);
        assert_eq!((item.url, item.title), (kept.url, kept.title));
        assert_eq!(item.domain, text("www.example.org"));
        assert_eq!(item.author, kept.author);
        assert_eq!(item.description, kept.description);
        assert_eq!(item.image_url, kept.image_url);
        assert_eq!(item.published_at, kept.published_at);
        Ok(())
    }

    #[test]
    fn the_duplicate_fills_what_the_kept_item_lacks() -> TestResult {
        let bare = NewItem {
            remote_id: Some(BookmarkId(500)),
            ..NewItem::new(Origin::Instapaper, Residence::Instapaper, at(0))
        };
        let item = merge_of(&waiting(), &bare)?;
        let duplicate = waiting();
        assert_eq!((item.url, item.title), (duplicate.url, duplicate.title));
        assert_eq!(item.domain, text("short.example"));
        assert_eq!(item.author, duplicate.author);
        assert_eq!(item.description, duplicate.description);
        assert_eq!(item.image_url, duplicate.image_url);
        assert_eq!(item.published_at, duplicate.published_at);
        Ok(())
    }

    #[test]
    fn the_domain_goes_with_the_url_that_stays() -> TestResult {
        let kept = NewItem {
            url: text("mailto:someone@example.org"),
            ..bookmark(500)
        };
        let item = merge_of(&waiting(), &kept)?;
        assert_eq!((item.url, item.domain), (kept.url, None));
        Ok(())
    }

    #[test]
    fn saving_again_decides_where_the_item_is() -> TestResult {
        // The whole place is the one of the later save: nothing of the other's
        // is left, as a folder under the Archive would be.
        for duplicate in places().into_iter().chain([folder(OTHER_REMOTE_FOLDER)]) {
            for kept in places() {
                let item = merge_of(&placed(duplicate, waiting()), &placed(kept, bookmark(500)))?;
                assert_eq!(Place::from(&item), duplicate, "over {kept:?}");
            }
        }
        for (duplicate, kept) in [(1, 2), (2, 1)] {
            let item = merge_of(
                &NewItem {
                    saved_at: at(duplicate),
                    ..waiting()
                },
                &NewItem {
                    saved_at: at(kept),
                    ..bookmark(500)
                },
            )?;
            assert_eq!(item.saved_at, at(2));
        }
        Ok(())
    }

    #[test]
    fn the_place_that_a_pull_brought_stays_after_an_uncertain_save() -> TestResult {
        // Where it was saved, then where the phone took the bookmark.
        for (saved, moved) in [INBOX, folder(OTHER_REMOTE_FOLDER)]
            .into_iter()
            .flat_map(|saved| places().map(|moved| (saved, moved)))
        {
            let mut connection = library()?;
            // The save timed out, but Instapaper stored it; the phone moved
            // the bookmark, and the pull brought it as a second item.
            let duplicate = store(&connection, &placed(saved, waiting()))?;
            let kept = store(&connection, &placed(moved, bookmark(500)))?;

            // What the outbox does: the phone's place is the newer one.
            let mut transaction = connection.transaction()?;
            let place = Place::from(&get(&transaction, kept)?);
            set_place(&transaction, duplicate, place)?;
            merge(&mut transaction, duplicate, kept)?;
            transaction.commit()?;
            let item = get(&connection, kept)?;
            assert_eq!(Place::from(&item), moved, "saved in {saved:?}");
        }
        Ok(())
    }

    #[test]
    fn a_merge_keeps_a_like_and_the_newer_progress() -> TestResult {
        for (duplicate, kept) in [(false, true), (true, false), (true, true), (false, false)] {
            let item = merge_of(
                &NewItem {
                    liked: duplicate,
                    ..waiting()
                },
                &NewItem {
                    liked: kept,
                    ..bookmark(500)
                },
            )?;
            assert_eq!(item.liked, duplicate || kept);
        }
        for (duplicate, kept, expected, seen) in [
            (
                progress(0.2, 9),
                progress(0.5, 10),
                progress(0.5, 10),
                Some(0.5),
            ),
            (
                progress(0.2, 10),
                progress(0.5, 10),
                progress(0.5, 10),
                Some(0.5),
            ),
            // The newer place is behind, and what was seen is not taken back.
            (
                progress(0.2, 11),
                progress(0.5, 10),
                progress(0.2, 11),
                Some(0.5),
            ),
            // The finished place is the older: the article was begun again.
            (
                progress(1.0, 10),
                progress(0.2, 11),
                progress(0.2, 11),
                Some(0.2),
            ),
            (
                progress(0.2, 11),
                progress(1.0, 10),
                progress(0.2, 11),
                Some(0.2),
            ),
            // The finished place is the newer: it stays finished.
            (
                progress(1.0, 11),
                progress(0.2, 10),
                progress(1.0, 11),
                Some(1.0),
            ),
            (None, progress(0.5, 10), progress(0.5, 10), Some(0.5)),
            (progress(0.2, 9), None, progress(0.2, 9), Some(0.2)),
            (None, None, None, None),
        ] {
            let item = merge_of(
                &NewItem {
                    progress: duplicate,
                    ..waiting()
                },
                &NewItem {
                    progress: kept,
                    ..bookmark(500)
                },
            )?;
            assert_eq!(item.progress, expected);
            assert_eq!(item.seen, seen);
        }
        Ok(())
    }

    #[test]
    fn a_merge_keeps_the_tags_of_both() -> TestResult {
        let mut connection = library()?;
        connection.execute("INSERT INTO tags (id, name) VALUES (3, 'wood')", [])?;
        let kept = store(&connection, &bookmark(500))?;
        let duplicate = store(&connection, &waiting())?;
        let other = store(&connection, &bookmark(501))?;
        for (item, tag) in [
            (kept, RUST),
            (kept, GNOME),
            (duplicate, GNOME),
            (duplicate, TagId(3)),
            (other, RUST),
        ] {
            put_tag(&connection, item, tag)?;
        }

        merged(&mut connection, duplicate, kept)?;
        let tags = |item: ItemId| {
            rows(
                &connection,
                &format!("SELECT tag_id FROM item_tags WHERE item_id = {}", item.0),
            )
        };
        assert_eq!(tags(kept)?.concat(), [1, 2, 3].map(Value::Integer));
        assert_eq!(tags(other)?.concat(), [Value::Integer(1)]);
        assert_eq!(search(&connection, "tags:wood")?, [kept]);
        Ok(check_index(&connection)?)
    }

    #[test]
    fn a_merge_keeps_the_more_complete_text() -> TestResult {
        /// A text: its plain form and whether the page looked paywalled, or
        /// nothing for one marked unavailable.
        type Text = Option<(&'static str, bool)>;

        let put = |connection: &Connection, item, content: Option<Text>| match content {
            None => Ok(0),
            Some(Some((plain_text, paywalled))) => {
                put_text(connection, item, plain_text, paywalled)
            }
            Some(None) => connection.execute(
                "INSERT INTO content (item_id, state, plain_text, source, fetched_at)
                 VALUES (?1, 'unavailable', '', 'local', 0)",
                [item],
            ),
        };
        let unavailable = Some(None);
        let free = |plain_text| Some(Some((plain_text, false)));
        let paywalled = |plain_text| Some(Some((plain_text, true)));
        for (duplicate, kept, expected) in [
            // Ready over none, or over unavailable.
            (free("ours"), None, free("ours")),
            (None, free("theirs"), free("theirs")),
            (free("ours"), unavailable, free("ours")),
            (unavailable, free("theirs"), free("theirs")),
            // The duplicate's mark does not stop the prefetch.
            (unavailable, None, None),
            (None, unavailable, unavailable),
            (None, None, None),
            // The whole article over a preview, even a longer one.
            (free("ours"), paywalled("theirs, longer"), free("ours")),
            (paywalled("ours, longer"), free("theirs"), free("theirs")),
            // Then the longer one, and the kept item's on a tie.
            (free("ours, longer"), free("theirs"), free("ours, longer")),
            (free("ours"), free("theirs, longer"), free("theirs, longer")),
            (free("ours"), free("them"), free("them")),
            // A NUL does not end a text: what follows it counts too.
            (
                free("o\0urs, longer"),
                free("theirs"),
                free("o\0urs, longer"),
            ),
            (
                paywalled("ours, longer"),
                paywalled("theirs"),
                paywalled("ours, longer"),
            ),
        ] {
            let mut connection = library()?;
            let kept_id = store(&connection, &bookmark(500))?;
            let duplicate_id = store(&connection, &waiting())?;
            put(&connection, kept_id, kept)?;
            put(&connection, duplicate_id, duplicate)?;

            merged(&mut connection, duplicate_id, kept_id)?;
            let stored: Vec<(ItemId, String, Option<String>, bool)> = connection
                .prepare("SELECT item_id, plain_text, markdown, paywalled FROM content")?
                .query_map([], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
                })?
                .collect::<rusqlite::Result<_>>()?;
            let expected: Vec<_> = expected
                .into_iter()
                .map(|content| match content {
                    Some((plain_text, paywalled)) => (
                        kept_id,
                        plain_text.to_owned(),
                        Some(format!("# {plain_text}")),
                        paywalled,
                    ),
                    None => (kept_id, String::new(), None, false),
                })
                .collect();
            assert_eq!(stored, expected, "{duplicate:?} into {kept:?}");
            check_index(&connection)?;
        }
        Ok(())
    }

    #[test]
    fn the_queue_of_the_duplicate_passes_to_the_kept_item() -> TestResult {
        let mut connection = library()?;
        let kept = store(&connection, &bookmark(500))?;
        let duplicate = store(&connection, &waiting())?;
        let other = store(&connection, &bookmark(501))?;
        for (item, remote_id, action) in [
            (duplicate, None, "save"),
            (kept, Some(500), "like"),
            (duplicate, None, "archive"),
            (other, Some(501), "delete"),
        ] {
            connection.execute(
                "INSERT INTO outbox (item_id, remote_id, action, data, attachment, created_at,
                                     attempts, not_before, sent_at)
                 VALUES (?1, ?2, ?3, '{\"a\":1}', x'00', 5, 2, 6, 7)",
                params![item, remote_id, action],
            )?;
        }

        merged(&mut connection, duplicate, kept)?;
        let row = |id, item: ItemId, remote_id, action: &str| {
            vec![
                Value::Integer(id),
                Value::Integer(item.0),
                Value::Integer(remote_id),
                Value::Text(action.to_owned()),
                Value::Text("{\"a\":1}".to_owned()),
                Value::Blob(vec![0]),
                Value::Integer(5),
                Value::Integer(2),
                Value::Integer(6),
                Value::Integer(7),
            ]
        };
        assert_eq!(
            rows(&connection, "SELECT * FROM outbox ORDER BY id")?,
            [
                row(1, kept, 500, "save"),
                row(2, kept, 500, "like"),
                row(3, kept, 500, "archive"),
                row(4, other, 501, "delete"),
            ]
        );
        Ok(())
    }

    #[test]
    fn only_a_waiting_save_merges_into_a_bookmark() -> TestResult {
        let mut connection = library()?;
        let kept = store(&connection, &bookmark(500))?;
        let other = store(&connection, &bookmark(501))?;
        let duplicate = store(&connection, &waiting())?;
        let url = store(&connection, &saved_url("https://short.example/x", 0))?;
        let document = store(
            &connection,
            &NewItem {
                origin: Origin::Document,
                ..saved_url("https://short.example/x", 0)
            },
        )?;
        let before = snapshot(&connection)?;
        for (what, duplicate, kept, error) in [
            ("itself", kept, kept, LibraryError::Statement),
            ("itself", duplicate, duplicate, LibraryError::Statement),
            ("another bookmark", other, kept, LibraryError::Statement),
            ("swapped", kept, duplicate, LibraryError::Statement),
            ("only here", url, kept, LibraryError::Statement),
            ("a document", document, kept, LibraryError::Statement),
            (
                "into one only here",
                duplicate,
                url,
                LibraryError::Statement,
            ),
            ("gone", ItemId(99), kept, LibraryError::NotFound),
            (
                "into one gone",
                duplicate,
                ItemId(99),
                LibraryError::NotFound,
            ),
        ] {
            let mut transaction = connection.transaction()?;
            assert_eq!(
                merge(&mut transaction, duplicate, kept).unwrap_err(),
                error,
                "{what}"
            );
            transaction.commit()?;
            assert_eq!(snapshot(&connection)?, before, "{what}");
        }
        Ok(())
    }

    #[test]
    fn a_merge_that_fails_leaves_nothing_even_if_the_caller_commits() -> TestResult {
        let mut connection = library()?;
        let kept = store(&connection, &bookmark(500))?;
        let duplicate = store(&connection, &waiting())?;
        put_tag(&connection, duplicate, RUST)?;
        put_text(&connection, duplicate, "Sanded by hand", false)?;
        connection.execute(
            "INSERT INTO outbox (item_id, action, created_at) VALUES (?1, 'save', 0)",
            [duplicate],
        )?;
        let before = snapshot(&connection)?;
        connection.execute_batch(
            "CREATE TEMP TRIGGER fail BEFORE DELETE ON main.items BEGIN
                 SELECT RAISE(ABORT, 'no');
             END;",
        )?;

        let mut transaction = connection.transaction()?;
        set_liked(&transaction, kept, false)?;
        merge(&mut transaction, duplicate, kept).unwrap_err();
        transaction.commit()?;

        // The caller's own write stays, and nothing of the merge.
        set_liked(&connection, kept, true)?;
        assert_eq!(snapshot(&connection)?, before);
        Ok(check_index(&connection)?)
    }

    #[tokio::test]
    async fn a_save_answered_with_a_known_bookmark_merges_in_one_call() -> TestResult {
        let library = Library::open_in_memory().await?;
        let (kept, duplicate, item) = library
            .call(|connection| {
                let kept = store(
                    connection,
                    &NewItem {
                        folder_id: None,
                        ..bookmark(500)
                    },
                )?;
                let duplicate = store(connection, &waiting())?;
                // What the outbox does with the server's answer.
                let mut transaction = connection.transaction()?;
                match set_on_instapaper(&transaction, duplicate, Some(BookmarkId(500))) {
                    Err(LibraryError::Duplicate) => {
                        merge(&mut transaction, duplicate, kept)?;
                    }
                    other => other?,
                }
                transaction.commit()?;
                let item = find_by_remote_id(connection, BookmarkId(500))?;
                Ok((kept, duplicate, item))
            })
            .await?;
        assert_eq!(
            item.map(|item| (item.id, item.archived)),
            Some((kept, false))
        );
        let gone = library
            .call(move |connection| get(connection, duplicate))
            .await;
        assert_eq!(gone.unwrap_err(), LibraryError::NotFound);
        Ok(())
    }
    // --- What stays in Lectern by choice ---------------------------------------

    #[test]
    fn the_choice_to_keep_an_item_in_lectern_is_stored_and_changes_nothing_else() -> TestResult {
        let connection = library()?;
        let id = store(&connection, &saved_url("https://example.org/a", 10))?;
        assert!(!stays_local(&connection, id)?, "no choice is no mark");
        let before = get(&connection, id)?;
        set_stays_local(&connection, id, true)?;
        assert!(stays_local(&connection, id)?);
        assert_eq!(get(&connection, id)?, before);
        // Where the item lives never changes the choice.
        set_on_instapaper(&connection, id, None)?;
        set_local_only(&connection, id)?;
        assert!(stays_local(&connection, id)?);
        set_stays_local(&connection, id, false)?;
        assert!(!stays_local(&connection, id)?);
        assert_eq!(
            stays_local(&connection, ItemId(99)),
            Err(LibraryError::NotFound)
        );
        assert_eq!(
            set_stays_local(&connection, ItemId(99), true),
            Err(LibraryError::NotFound)
        );
        Ok(())
    }

    #[test]
    fn a_pull_never_writes_the_choice_and_a_restored_item_starts_without_one() -> TestResult {
        let connection = library()?;
        let id = store(&connection, &bookmark(500))?;
        set_stays_local(&connection, id, true)?;
        // The pull stores the same bookmark again, with a change.
        let again = NewItem {
            liked: false,
            ..bookmark(500)
        };
        assert_eq!(store(&connection, &again)?, id);
        assert!(stays_local(&connection, id)?);
        // `restore` puts back what the item is, which has no choice in it: the
        // caller that deleted it puts the choice back (the facade does).
        let item = get(&connection, id)?;
        delete(&connection, id)?;
        restore(&connection, &item)?;
        assert!(!stays_local(&connection, id)?);
        Ok(())
    }

    #[test]
    fn only_what_could_go_to_instapaper_and_has_no_choice_is_unsent() -> TestResult {
        let connection = library()?;
        let plain = store(&connection, &saved_url("https://example.org/plain", 10))?;
        let newest = store(&connection, &saved_url("https://example.org/newest", 40))?;
        let kept = store(&connection, &saved_url("https://example.org/kept", 20))?;
        set_stays_local(&connection, kept, true)?;
        let in_remote_folder = store(
            &connection,
            &NewItem {
                folder_id: Some(REMOTE_FOLDER),
                ..saved_url("https://example.org/folder", 30)
            },
        )?;
        // A folder only in Lectern is a choice too.
        store(
            &connection,
            &NewItem {
                folder_id: Some(LOCAL_FOLDER),
                ..saved_url("https://example.org/local-folder", 50)
            },
        )?;
        // On Instapaper already.
        store(&connection, &bookmark(500))?;
        // A document of the owner is not an article to send.
        store(
            &connection,
            &NewItem {
                url: text("https://example.org/document"),
                ..NewItem::new(Origin::Document, Residence::Local, at(60))
            },
        )?;
        // A file: no URL, and a text to upload.
        let file = store(
            &connection,
            &NewItem::new(Origin::Url, Residence::Local, at(5)),
        )?;
        put_text(&connection, file, "Notes", false)?;
        // No URL and no text: there is nothing to send.
        store(
            &connection,
            &NewItem::new(Origin::Url, Residence::Local, at(6)),
        )?;
        assert_eq!(
            unsent(&connection)?,
            [newest, in_remote_folder, plain, file],
            "newest first"
        );
        Ok(())
    }

    #[test]
    fn a_deleted_folder_sends_its_items_back_to_the_ones_that_could_go() -> TestResult {
        let connection = library()?;
        let id = store(
            &connection,
            &NewItem {
                folder_id: Some(LOCAL_FOLDER),
                ..saved_url("https://example.org/a", 10)
            },
        )?;
        assert_eq!(unsent(&connection)?, []);
        connection.execute("DELETE FROM folders WHERE id = ?1", [LOCAL_FOLDER])?;
        assert_eq!(unsent(&connection)?, [id]);
        Ok(())
    }
}
