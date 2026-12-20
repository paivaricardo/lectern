// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Deleting, and the undo of a save and of a delete.
//!
//! A delete takes the article out of the library at once, and answers with a
//! [`Deleted`], which has all that puts it back. It is in memory only: the
//! undo reaches every action since Lectern opened, and no further. What the
//! undo does depends on what became of the delete:
//!
//! - It was never sent: the row goes, the article is back as it was, with its
//!   local id and its rows in the queue, and Instapaper never hears of it. If a
//!   pull ended in between, it passed over the bookmark, so the next one is
//!   complete.
//! - It was sent, whether or not the answer is known: the article is back, and
//!   a new save goes to Instapaper, with its place, its tags, its like and its
//!   progress. The save waits for a delete with no answer. It goes to the top
//!   of the list, as the API takes no date. The bookmark is a new one, so what
//!   the old one had on Instapaper alone, its highlights, is lost; the answer is
//!   [`Restored::SavedAgain`], and not [`Restored::Back`], so that the screen
//!   can say it.
//!
//! An undo that finds the world changed never overwrites anything: see
//! [`Restored`] and [`RestoredFolder`]. Creating a tag has no undo, as
//! Instapaper has no call that deletes one.
//!
//! Known limit: Instapaper does not say whether a save made the bookmark or
//! found it there. One that another app saved between the last pull and the
//! moment the save leaves here, which may be days later without a network, is
//! taken for ours, and the undo of the save deletes it.

use jiff::Timestamp;
use rusqlite::{Connection, OptionalExtension, Transaction};

use super::push::folder_place;
use super::queue::{self, RowId, Stored};
use super::{queue_on, queue_order, queue_whole, Action, Destination};
use crate::instapaper::types::{self as remote, UserId};
use crate::library::content::{self, Text};
use crate::library::items::{self, Place};
use crate::library::types::{ContentSource, Folder, FolderId, Item, ItemId, Residence, Tag};
use crate::library::{folders, tags, LibraryError};
use crate::sync::account;

/// What the library and Instapaper were to each other when something was
/// deleted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Moment {
    pub(super) account: Option<UserId>,
    /// `sync_state.since`, which each whole pull moves.
    pub(super) since: Option<i64>,
}

impl Moment {
    pub(super) fn now(connection: &Connection) -> Result<Self, LibraryError> {
        Ok(Self {
            account: account::account(connection)?,
            since: connection
                .query_row(
                    "SELECT since FROM sync_state WHERE service = 'instapaper'",
                    [],
                    |row| row.get(0),
                )
                .optional()?
                .flatten(),
        })
    }
}

/// A row that left the queue, with its attachment.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Kept {
    pub(super) row: Stored,
    pub(super) attachment: Option<Vec<u8>>,
}

impl Kept {
    pub(super) fn of(connection: &Connection, row: Stored) -> Result<Self, LibraryError> {
        Ok(Self {
            attachment: queue::attachment(connection, row.id)?,
            row,
        })
    }
}

// --- The undo of a save -----------------------------------------------------

/// The undo of a [`save`](super::save) that made a new article. Only a save
/// gives one, so an article that was there before it is never deleted.
///
/// It keeps whether the library was known to hold all that the account has when
/// the article was saved ([`proved`]): what the save answers with, a bookmark
/// that it made or one that was there already, is told by that and not by what
/// the library knows when the undo comes, which may be weeks later or after a
/// pull that has since come.
#[derive(Debug, PartialEq, Eq)]
pub struct Unsave {
    item: ItemId,
    proved: bool,
}

/// What came of an [`undo_save`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unsaved {
    /// The article is gone.
    Gone,
    /// It stays: it may have been on Instapaper before the save. Either it
    /// became one with an article that was already here, or the library was not
    /// known to hold all that the account has when it was saved, and nobody
    /// knows.
    Kept,
}

impl Unsave {
    pub(super) fn of(item: ItemId, proved: bool) -> Self {
        Self { item, proved }
    }
}

/// Undoes a save. One never sent leaves no trace, here or there; after it was
/// sent, a delete is queued.
pub fn undo_save(
    transaction: &Transaction<'_>,
    undo: &Unsave,
    now: Timestamp,
) -> Result<Unsaved, LibraryError> {
    let item = match items::get(transaction, undo.item) {
        Ok(item) => item,
        Err(LibraryError::NotFound) => return Ok(Unsaved::Kept),
        Err(error) => return Err(error),
    };
    let never_sent = item.residence == Residence::Local
        || (item.remote_id.is_none()
            && queue::save_of(transaction, item.id)?.is_none_or(|save| save.sent_at.is_none()));
    if !never_sent && !undo.proved {
        return Ok(Unsaved::Kept);
    }
    delete(transaction, item.id, now, None)?;
    Ok(Unsaved::Gone)
}

/// How old the proof may be for a save to count on it: the interval of the sync
/// goes up to a day, and a pull that is late or fails once does not take it away.
const PROOF_LASTS: i64 = 2 * 24 * 3_600;

/// Whether the library is known to hold all that the account has, at `now`: a
/// whole pull read to its end, or missing a few at most, ended not long ago
/// (`sync_state.known_at`, which every such pull moves). Not the time of the last
/// pull ([`last_pull`](super::push::last_pull)), which every whole pull writes.
/// With the app closed or the account disconnected for weeks, a bookmark that
/// another app made may be on the account and not here.
pub(super) fn proved(connection: &Connection, now: Timestamp) -> Result<bool, LibraryError> {
    let known: Option<i64> = connection
        .query_row(
            "SELECT known_at FROM sync_state WHERE service = 'instapaper'",
            [],
            |row| row.get(0),
        )
        .optional()?
        .flatten();
    Ok(known.is_some_and(|known| (0..PROOF_LASTS).contains(&(now.as_second() - known))))
}

// --- Deleting an article ----------------------------------------------------

/// A deleted article, with all that puts it back ([`undo_delete`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Deleted {
    at: Moment,
    item: Item,
    tags: Vec<Tag>,
    text: Text,
    /// Where the text was looked for, and when, if there is none to be had.
    unavailable: Option<(ContentSource, i64)>,
    /// What the queue had for it.
    rows: Vec<Kept>,
    /// The row that deletes it on Instapaper, if it is there.
    delete: Option<RowId>,
    /// Another article that already had its URL.
    twin: Option<ItemId>,
}

/// Deletes an article, with its text and its tags. If it lives on Instapaper
/// the delete is queued, and not sent before `not_before`.
///
/// Its images stay on the disk while the answer can undo it: the caller knows
/// for how long, and cleans the cache after that.
pub fn delete(
    transaction: &Transaction<'_>,
    item: ItemId,
    now: Timestamp,
    not_before: Option<Timestamp>,
) -> Result<Deleted, LibraryError> {
    let stored = items::get(transaction, item)?;
    let rows = queue::of_item(transaction, item)?
        .into_iter()
        .map(|row| Kept::of(transaction, row))
        .collect::<Result<Vec<_>, _>>()?;
    let mut deleted = Deleted {
        at: Moment::now(transaction)?,
        tags: tags::of_item(transaction, item)?,
        text: content::get(transaction, item)?,
        unavailable: transaction
            .query_row(
                "SELECT source, fetched_at FROM content
                 WHERE item_id = ?1 AND state = 'unavailable'",
                [item],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?,
        item: stored,
        rows,
        delete: None,
        twin: None,
    };
    items::delete(transaction, item)?;
    let twin = match &deleted.item.url {
        Some(url) => items::find_by_url(transaction, url)?,
        None => None,
    };
    deleted.twin = twin.as_ref().map(|twin| twin.id);
    // A page of a pull brought the bookmark that the save of this article made,
    // and the pull is still to meet the two: the user sees both, so the one that
    // they leave stays, here and there.
    let brought =
        deleted.item.remote_id.is_none() && twin.is_some_and(|twin| twin.remote_id.is_some());

    let mut save_sent = false;
    for Kept { row, .. } in &deleted.rows {
        match row.action {
            Some(Action::Save { .. }) if row.sent_at.is_some() && brought => {
                queue::remove(transaction, row.id)?;
                account::request_complete_pull(transaction)?;
            }
            // It may have arrived: the row stays, to learn the bookmark's id.
            Some(Action::Save { item, refused, .. }) if row.sent_at.is_some() => {
                let url = deleted.item.url.clone();
                queue::rewrite(transaction, row.id, &Action::Save { item, url, refused })?;
                save_sent = true;
            }
            Some(Action::Upload { .. }) if row.sent_at.is_some() => save_sent = true,
            _ => {
                queue::remove(transaction, row.id)?;
            }
        }
    }
    let bookmark = deleted.item.remote_id;
    if bookmark.is_some() || save_sent {
        let action = Action::Delete {
            item,
            url: deleted.item.url.clone(),
        };
        let row = queue::add(transaction, &action, None, now, not_before)?;
        if let Some(bookmark) = bookmark {
            queue::set_bookmark(transaction, item, bookmark)?;
        }
        deleted.delete = Some(row);
    }
    Ok(deleted)
}

/// What came of an [`undo_delete`], with the place the article has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Restored {
    /// The article is back, with the id it had, and Instapaper has the bookmark
    /// it had, with all that was on it. If its folder is gone, it is in To Read.
    Back { item: ItemId, place: Place },
    /// The article is back, with the id it had, but the delete had reached
    /// Instapaper, or may have: a new save goes there, and the bookmark is a new
    /// one. What the old one had on Instapaper alone is lost, such as its
    /// highlights, and it goes to the top of the list, as the API takes no date.
    /// The screen can say so.
    SavedAgain { item: ItemId, place: Place },
    /// An article with the same URL, or the same bookmark, is there already.
    /// Nothing changed.
    Already { item: ItemId, place: Place },
    /// The article is back, but only in Lectern: it was already deleted on
    /// Instapaper and has no URL to save again, or the account is another one.
    OnlyHere { item: ItemId, place: Place },
}

/// Undoes a [`delete`].
pub fn undo_delete(
    transaction: &Transaction<'_>,
    deleted: &Deleted,
    now: Timestamp,
) -> Result<Restored, LibraryError> {
    if let Some(there) = already_there(transaction, deleted)? {
        return Ok(Restored::Already {
            item: there.id,
            place: Place::from(&there),
        });
    }
    let moment = Moment::now(transaction)?;
    let lived_there = deleted.item.residence == Residence::Instapaper;
    let row = match deleted.delete {
        Some(row) => queue::get(transaction, row)?,
        None => None,
    };
    let is_untouched = never_sent(deleted.delete, row.as_ref());

    let item = deleted.item.id;
    if !lived_there {
        let place = bring_back(transaction, deleted, deleted.item.clone())?;
        return Ok(Restored::Back { item, place });
    }
    if moment.account != deleted.at.account {
        let place = bring_back(transaction, deleted, only_here(&deleted.item))?;
        return Ok(Restored::OnlyHere { item, place });
    }
    if is_untouched {
        // The save may have been answered in between.
        let remote_id = row.as_ref().and_then(|row| row.remote_id);
        let remote_id = remote_id.or(deleted.item.remote_id);
        if let Some(row) = row {
            queue::remove(transaction, row.id)?;
        }
        let place = bring_back(
            transaction,
            deleted,
            Item {
                remote_id,
                ..deleted.item.clone()
            },
        )?;
        for Kept { row, attachment } in &deleted.rows {
            if let Some(there) = queue::get(transaction, row.id)? {
                // The save, still with no answer. The URL is the item's again.
                queue::set_item(transaction, there.id, item)?;
                if let Some(Action::Save { item, refused, .. }) = there.action {
                    let url = None;
                    queue::rewrite(transaction, there.id, &Action::Save { item, url, refused })?;
                }
            } else if remote_id.is_none() || !row.creates_bookmark() {
                let attachment = attachment.as_deref();
                queue::put_back(transaction, row, Some(item), remote_id, attachment)?;
            }
        }
        if moment.since != deleted.at.since {
            account::request_complete_pull(transaction)?;
        }
        return Ok(Restored::Back { item, place });
    }
    if deleted.item.url.is_none() {
        let place = bring_back(transaction, deleted, only_here(&deleted.item))?;
        return Ok(Restored::OnlyHere { item, place });
    }
    let place = bring_back(
        transaction,
        deleted,
        Item {
            remote_id: None,
            ..deleted.item.clone()
        },
    )?;
    queue_whole(transaction, item, None, now, None)?;
    Ok(Restored::SavedAgain { item, place })
}

/// Whether Instapaper never heard of a delete: there was none to send, or its
/// row is still in the queue, with no mark.
fn never_sent(delete: Option<RowId>, row: Option<&Stored>) -> bool {
    delete.is_none() || row.is_some_and(|row| row.sent_at.is_none())
}

/// The article that took the place of a deleted one, if any.
fn already_there(connection: &Connection, deleted: &Deleted) -> Result<Option<Item>, LibraryError> {
    match items::get(connection, deleted.item.id) {
        Ok(item) => return Ok(Some(item)),
        Err(LibraryError::NotFound) => {}
        Err(error) => return Err(error),
    }
    if let Some(bookmark) = deleted.item.remote_id {
        if let Some(there) = items::find_by_remote_id(connection, bookmark)? {
            return Ok(Some(there));
        }
    }
    let Some(url) = &deleted.item.url else {
        return Ok(None);
    };
    let there = items::find_by_url(connection, url)?;
    Ok(there.filter(|there| Some(there.id) != deleted.twin))
}

fn only_here(item: &Item) -> Item {
    Item {
        residence: Residence::Local,
        remote_id: None,
        ..item.clone()
    }
}

/// Puts an article back with its id, its tags and its text, and answers the
/// place it has.
fn bring_back(
    transaction: &Transaction<'_>,
    deleted: &Deleted,
    mut item: Item,
) -> Result<Place, LibraryError> {
    if let Some(folder) = item.folder_id {
        let is_there = if item.residence == Residence::Instapaper {
            folder_place(transaction, folder)?.folder_id.is_some()
        } else {
            match folders::get(transaction, folder) {
                Ok(_) => true,
                Err(LibraryError::NotFound) => false,
                Err(error) => return Err(error),
            }
        };
        if !is_there {
            item.folder_id = None;
        }
    }
    items::restore(transaction, &item)?;
    for tag in &deleted.tags {
        let there = match tags::get(transaction, tag.id) {
            Ok(tag) => Some(tag),
            Err(LibraryError::NotFound) => tags::find_by_name(transaction, &tag.name)?,
            Err(error) => return Err(error),
        };
        let tag = match there {
            Some(tag) => tag.id,
            None => tags::create(transaction, &tag.name)?,
        };
        tags::add_to_item(transaction, item.id, tag)?;
    }
    if let Text::Ready(text) = &deleted.text {
        content::store(transaction, item.id, text)?;
    }
    if let Some((source, at)) = deleted.unavailable {
        let at = Timestamp::from_second(at).map_err(|_| LibraryError::InvalidData)?;
        content::mark_unavailable(transaction, item.id, source, at)?;
    }
    Ok(Place::from(&item))
}

// --- Deleting a folder ------------------------------------------------------

/// A deleted folder, with all that puts it back ([`undo_delete_folder`]).
#[derive(Debug, Clone, PartialEq)]
pub struct DeletedFolder {
    at: Moment,
    folder: Folder,
    /// Its place in the list, as a reorder numbers the others again.
    place: usize,
    articles: Vec<ItemId>,
    /// Those whose move into it was still in the queue.
    moved: Vec<ItemId>,
    /// The last row of the queue by then.
    last_row: RowId,
    creation: Option<Stored>,
    delete: Option<RowId>,
}

/// Deletes a folder. Its articles go back to To Read, as on Instapaper, where
/// the delete is not sent before `not_before`.
pub fn delete_folder(
    transaction: &Transaction<'_>,
    folder: FolderId,
    now: Timestamp,
    not_before: Option<Timestamp>,
) -> Result<DeletedFolder, LibraryError> {
    let place = folders::list(transaction)?
        .iter()
        .position(|there| there.id == folder)
        .ok_or(LibraryError::NotFound)?;
    let articles = transaction
        .prepare_cached("SELECT id FROM items WHERE folder_id = ?1 ORDER BY id")?
        .query_map([folder], |row| row.get(0))?
        .collect::<rusqlite::Result<Vec<ItemId>>>()?;
    let mut moved = Vec::new();
    for article in &articles {
        for row in queue::of_item(transaction, *article)? {
            if let Some(Action::Move { item, .. }) = row.action {
                let to = Destination::Inbox;
                queue::rewrite(transaction, row.id, &Action::Move { item, to })?;
                moved.push(*article);
            }
        }
    }
    let mut creation = None;
    for row in queue::named(transaction, "create_folder")? {
        if row.action == Some(Action::CreateFolder { folder }) {
            queue::remove(transaction, row.id)?;
            creation = Some(row);
        }
    }
    let last_row = queue::last_given(transaction)?;
    let at = Moment::now(transaction)?;
    let stored = folders::delete(transaction, folder)?;

    let creation_sent = creation.as_ref().is_some_and(|row| row.sent_at.is_some());
    let delete = if stored.remote_id.is_some() || creation_sent {
        let action = Action::DeleteFolder {
            folder,
            title: stored.title.clone(),
            remote_id: stored.remote_id,
        };
        Some(queue::add(transaction, &action, None, now, not_before)?)
    } else {
        None
    };
    Ok(DeletedFolder {
        at,
        folder: stored,
        place,
        articles,
        moved,
        last_row,
        creation,
        delete,
    })
}

/// What came of an [`undo_delete_folder`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestoredFolder {
    /// The folder is back, with the id it had.
    Back { folder: FolderId },
    /// A folder with the same title is there already, and the articles are in
    /// it.
    Already { folder: FolderId },
    /// The folder is back, but only in Lectern, as the account is another one.
    OnlyHere { folder: FolderId },
}

/// Undoes a [`delete_folder`]. The articles that are still in To Read go back
/// into the folder; one that the user moved since stays where it is.
pub fn undo_delete_folder(
    transaction: &Transaction<'_>,
    deleted: &DeletedFolder,
    now: Timestamp,
) -> Result<RestoredFolder, LibraryError> {
    let same_title = |folder: &&Folder| folder.title.eq_ignore_ascii_case(&deleted.folder.title);
    let folders = folders::list(transaction)?;
    if let Some(there) = folders.iter().find(same_title) {
        fill(transaction, deleted, there, true, now)?;
        return Ok(RestoredFolder::Already { folder: there.id });
    }

    let moment = Moment::now(transaction)?;
    let folder = deleted.folder.id;
    if deleted.folder.residence == Residence::Local {
        put_folder_back(transaction, deleted, &deleted.folder, now)?;
        fill(transaction, deleted, &deleted.folder, false, now)?;
        return Ok(RestoredFolder::Back { folder });
    }
    if moment.account != deleted.at.account {
        let local = Folder {
            residence: Residence::Local,
            remote_id: None,
            ..deleted.folder.clone()
        };
        put_folder_back(transaction, deleted, &local, now)?;
        fill(transaction, deleted, &local, false, now)?;
        return Ok(RestoredFolder::OnlyHere { folder });
    }

    let row = match deleted.delete {
        Some(row) => queue::get(transaction, row)?,
        None => None,
    };
    let is_untouched = never_sent(deleted.delete, row.as_ref());
    if let Some(row) = &row {
        queue::remove(transaction, row.id)?;
    }
    if is_untouched {
        // The creation may have been answered in between.
        let remote_id = match row.and_then(|row| row.action) {
            Some(Action::DeleteFolder { remote_id, .. }) => remote_id,
            _ => deleted.folder.remote_id,
        };
        let back = Folder {
            remote_id,
            ..deleted.folder.clone()
        };
        put_folder_back(transaction, deleted, &back, now)?;
        if let Some(creation) = deleted.creation.as_ref().filter(|_| remote_id.is_none()) {
            queue::put_back(transaction, creation, None, None, None)?;
        }
        // With nothing queued since, Instapaper has the articles in the folder,
        // but for those whose move was still to be sent.
        let last_row = deleted.delete.unwrap_or(deleted.last_row);
        let queued = queue::last_given(transaction)? > last_row;
        fill(transaction, deleted, &back, queued, now)?;
        if moment.since != deleted.at.since {
            account::request_complete_pull(transaction)?;
        }
        return Ok(RestoredFolder::Back { folder });
    }
    let back = Folder {
        remote_id: None::<remote::FolderId>,
        ..deleted.folder.clone()
    };
    put_folder_back(transaction, deleted, &back, now)?;
    queue::add(
        transaction,
        &Action::CreateFolder { folder },
        None,
        now,
        None,
    )?;
    // A folder created again is the last one there.
    queue_order(transaction, now)?;
    fill(transaction, deleted, &back, true, now)?;
    Ok(RestoredFolder::Back { folder })
}

/// Puts a folder back with its id, in the place it had in the list. If its
/// number no longer says that place, as after a reorder, all are numbered
/// again and the order is queued.
fn put_folder_back(
    transaction: &Transaction<'_>,
    deleted: &DeletedFolder,
    folder: &Folder,
    now: Timestamp,
) -> Result<(), LibraryError> {
    folders::restore(transaction, folder)?;
    let order: Vec<FolderId> = folders::list(transaction)?.iter().map(|f| f.id).collect();
    let mut wanted: Vec<FolderId> = order
        .iter()
        .copied()
        .filter(|id| *id != folder.id)
        .collect();
    wanted.insert(deleted.place.min(wanted.len()), folder.id);
    if order != wanted {
        folders::reorder(transaction, &wanted)?;
        queue_order(transaction, now)?;
    }
    Ok(())
}

/// Puts the articles of a deleted folder into `folder`, but for those that left
/// To Read since, and those that cannot go into it (DEC-052).
fn fill(
    transaction: &Transaction<'_>,
    deleted: &DeletedFolder,
    folder: &Folder,
    queued: bool,
    now: Timestamp,
) -> Result<(), LibraryError> {
    let to = Destination::Folder(folder.id);
    for article in &deleted.articles {
        let item = match items::get(transaction, *article) {
            Ok(item) => item,
            Err(LibraryError::NotFound) => continue,
            Err(error) => return Err(error),
        };
        let left = Place::from(&item) != Destination::Inbox.place();
        let refused =
            item.residence == Residence::Instapaper && folder.residence == Residence::Local;
        if left || refused {
            continue;
        }
        items::set_place(transaction, item.id, to.place())?;
        if queued || deleted.moved.contains(&item.id) {
            queue_on(
                transaction,
                &Action::Move { item: item.id, to },
                item.id,
                now,
            )?;
        }
    }
    Ok(())
}
