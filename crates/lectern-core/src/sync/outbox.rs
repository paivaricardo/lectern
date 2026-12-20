// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The outbox: an action on an article takes effect at once in the library,
//! waits in a queue, is sent to Instapaper later, and can be undone. It never
//! loses an article, never brings back one that was deleted, and never calls
//! the API with the switch off.
//!
//! # The functions
//!
//! Each runs in the transaction of its caller, which commits, and none touches
//! the network. What it does to the library is done when it returns; what goes
//! to Instapaper is a row in the `outbox` table, in the order of the actions.
//!
//! | The user                     | Call                                           |
//! | ---------------------------- | ---------------------------------------------- |
//! | saves a page, sends a file   | [`save`], [`upload`]; [`undo_save`]            |
//! | sends what stayed only here  | [`send`]                                       |
//! | moves, likes, reads, tags    | [`move_item`], [`put_back`], [`like`],         |
//! |                              | [`record_progress`], [`add_tag`], [`remove_tag`] |
//! | deletes an article           | [`delete`]; [`undo_delete`]                    |
//! | creates, renames, orders     | [`create_tag`], [`rename_tag`],                |
//! |                              | [`create_folder`], [`reorder_folders`]         |
//! | deletes a folder             | [`delete_folder`]; [`undo_delete_folder`]      |
//!
//! [`push`](fn@push) sends the queue, and [`after_pull`] is for the pull. The
//! rules of the order and of the failures are in the docs of the module
//! `push`, and those of the undo in the module `undo`.
//!
//! # What the caller does
//!
//! - A delete or a save with an undo is given a `not_before`: the push does not
//!   send it before. The caller keeps the [`Deleted`], [`DeletedFolder`] or
//!   [`Unsave`] for as long as the undo is offered, and only that long: they are
//!   in memory, and an undo after Lectern closed is not possible. The images of
//!   a deleted article stay on the disk as long, and go after.
//! - Nothing is lost when the app is closed in the middle of a push, or when an
//!   answer never comes: a request that may have arrived is marked, and the next push
//!   looks before it sends it again.
//! - The pull does not run during a push, nor the push during a pull. The pull
//!   passes over a bookmark that has a delete in the queue, and over a folder
//!   that [`Action::deletes_folder`] says. The transaction that ends a whole
//!   pull calls [`after_pull`], and the notices that it returns go to the user,
//!   as those of [`push`](fn@push).
//!
//! After a push, [`Pushed::stopped`] says what to do, and [`Pushed::next`] when:
//!
//! | [`Stopped`]   | The caller                                                 |
//! | ------------- | ---------------------------------------------------------- |
//! | `NotSyncing`  | nothing: the switch is off or the account changed          |
//! | `Offline`     | tries again when the network is back; no attempt counted   |
//! | `TokenRefused`| asks for a new token; the queue waits for it               |
//! | `Suspended`   | tells that Instapaper does not let Lectern in, and waits   |
//! | `RateLimited` | waits for `next`, at most a day: the whole queue waits     |
//! | `Failing`     | waits for `next`: a minute, doubling, up to six hours; the |
//! |               | whole queue waits, and the next stop is longer             |
//!
//! A [`Notice`] is to be told to the user, and the screens follow the items and
//! the folders that it names. A refused row leaves the queue, and with it a
//! complete pull, which puts back what Instapaper has. An error of the push is
//! of the library alone, such as a full disk: the rows are still there.
//!
//! # How a row leaves the queue
//!
//! A row leaves the queue because it was sent, or with
//! [`request_complete_pull`](super::account::request_complete_pull) in the same
//! transaction. While it waited, the pull passed over what the server said of
//! its fields, and a later `since` does not say it again: the answer to the
//! action puts them right, or else only a complete pull does.
//!
//! So two actions do not cancel out, even when one undoes the other. Those on
//! the same thing, such as the place, the like, the progress or one tag of an
//! item, become the last one, and that one is sent: each says how the thing is
//! to be, so it does no harm when it already is. "Like" and then "unlike" sends
//! the unlike.
//!
//! Only a save never sent and the delete of its item cancel out, with no pull:
//! Instapaper never heard of the bookmark. A save of uncertain result, whose
//! answer did not come, was sent.
//!
//! # Limits
//!
//! - A push makes one request at a time, in the order of the rows, and ends the
//!   pass at the second failure. A row fails ten times before it is refused, and
//!   only if a whole pull ended after the failure before the last, so that
//!   something went through; it is put off a minute, then twice as long each
//!   time, up to six hours, or as long as Instapaper asks, up to a day. A 429
//!   is kept in the library (`sync_state.paused_until`): until it is over no push
//!   sends anything, for the old rows and the new ones, and says when to come
//!   back. A 5xx or a lost network is not kept, so a new action may try once.
//! - A push never deletes an article of the library. When the save of a deleted
//!   article is answered with a bookmark that another article has, that one
//!   stays and the delete is dropped. So an article may come back that the user
//!   deleted, when its save had arrived with no answer and a pull brought it
//!   under another address.
//! - The pull has a rule of its own, which this module relies on: a pull that
//!   passed over a bookmark for its `delete`, and that finds no such row at its
//!   end (the delete was undone, or answered, meanwhile), or `since` turned NULL
//!   on the way, ends with `since` NULL, so that the next one is complete. An
//!   undo in the middle of a pull would otherwise lose a change made in another
//!   app.
//! - One transaction costs what the queue has left: with a thousand actions
//!   after a week offline, 800 requests, the longest transaction 9 ms.
//! - A page that another app saved between the last pull and the save from here
//!   is taken for ours, and the undo of the save deletes it.
//! - A tag cannot be deleted: Instapaper has no call for it.

use jiff::Timestamp;
use rusqlite::{Connection, Transaction};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::account;
use crate::instapaper::types as remote;
use crate::library::items::{self, NewItem, Place};
use crate::library::types::{Folder, FolderId, ItemId, Progress, Residence, TagId};
use crate::library::{folders, tags, LibraryError};

#[cfg(test)]
mod behavior;
mod push;
mod queue;
mod trace;
mod undo;

pub use self::push::{after_pull, push, Notice, Pushed, Refusal, Stopped};
pub use self::trace::{left, save_may_carry, trace, traced, untrace, Thing, Trace};
pub use self::undo::{
    delete, delete_folder, undo_delete, undo_delete_folder, undo_save, Deleted, DeletedFolder,
    Restored, RestoredFolder, Unsave, Unsaved,
};

/// What a row of the `outbox` table asks of Instapaper.
///
/// The row has the name of the action in `action` and the rest in `data`, a
/// JSON object ([`Self::encode`], [`Self::decode`]); the bookmark it is about,
/// when its id is known, is in `remote_id`, and the file of an upload in
/// `attachment`. Both forms are in the users' files, so they never change once
/// they ship.
///
/// An action on an item has its local id, which the row's own `item_id` loses
/// when the item is deleted. What the library still has when the action is sent
/// is not copied here, but read then: the URL of a save, the title of a folder,
/// the name of a tag, the order of the folders.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", content = "data", rename_all = "snake_case")]
pub enum Action {
    /// Save the item's URL (`POST /bookmarks`).
    Save {
        #[serde(with = "LocalItem")]
        item: ItemId,
        /// The URL, once the item is gone: it was deleted while nobody knew
        /// whether the save had arrived.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        url: Option<String>,
        /// How many times Instapaper refused it with a 400.
        #[serde(default, skip_serializing_if = "is_zero")]
        refused: u32,
    },
    /// Send the row's `attachment`, a file of this name
    /// (`POST /bookmarks/upload`).
    Upload {
        #[serde(with = "LocalItem")]
        item: ItemId,
        file_name: String,
    },
    /// Put the item in To Read, in the Archive or in a folder: one request,
    /// since an article is in one place only (`POST /bookmarks/{id}/move`,
    /// DEC-060).
    Move {
        #[serde(with = "LocalItem")]
        item: ItemId,
        to: Destination,
    },
    /// Put the item in Favorites, or take it out (`/bookmarks/{id}/like`).
    Like {
        #[serde(with = "LocalItem")]
        item: ItemId,
        liked: bool,
    },
    /// Record how far the reader has got (`POST /bookmarks/{id}`).
    Progress {
        #[serde(with = "LocalItem")]
        item: ItemId,
        progress: remote::Progress,
    },
    /// Put a tag on the item (`POST /bookmarks/{id}/tags`).
    AddTag {
        #[serde(with = "LocalItem")]
        item: ItemId,
        tag: QueuedTag,
    },
    /// Take a tag off the item (`POST /bookmarks/{id}/tags`).
    RemoveTag {
        #[serde(with = "LocalItem")]
        item: ItemId,
        tag: QueuedTag,
    },
    /// Delete the bookmark for good (`DELETE /bookmarks/{id}`). The item is
    /// already gone here.
    Delete {
        #[serde(with = "LocalItem")]
        item: ItemId,
        /// The URL it had, which holds back a later save of the same one until
        /// the delete is done.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        url: Option<String>,
    },
    /// Create a tag (`POST /tags`).
    CreateTag { tag: QueuedTag },
    /// Give a tag the name it has here (`POST /tags/{id}`).
    RenameTag { tag: QueuedTag },
    /// Create a folder (`POST /folders`).
    CreateFolder {
        #[serde(with = "LocalFolder")]
        folder: FolderId,
    },
    /// Delete a folder (`DELETE /folders/{id}`). It is already gone here.
    DeleteFolder {
        #[serde(with = "LocalFolder")]
        folder: FolderId,
        /// To find it, when nobody knows whether its creation had arrived.
        title: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        remote_id: Option<remote::FolderId>,
    },
    /// Put every folder in the order they have here (`POST /folders/reorder`).
    ReorderFolders {},
}

/// Where an [`Action::Move`] puts an item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Destination {
    Inbox,
    Archive,
    /// The local id: the folder may still have no other.
    Folder(#[serde(with = "LocalFolder")] FolderId),
}

/// A tag, as an action keeps it.
///
/// The local id is gone when two tags become one, and the name then tells
/// which one it is now; Instapaper takes a tag off a bookmark by its own id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueuedTag {
    #[serde(with = "LocalTag")]
    pub id: TagId,
    pub name: String,
    /// Instapaper's id, when the tag had one as the action was queued.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_id: Option<remote::TagId>,
}

/// Something of an item that an action changes and that Instapaper has too.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Field {
    /// In To Read, in the Archive or in a folder: one thing only (DEC-060).
    Place,
    /// When it was saved, which orders the lists.
    SavedAt,
    Liked,
    Progress,
    Tags,
}

impl Field {
    pub const ALL: [Self; 5] = [
        Self::Place,
        Self::SavedAt,
        Self::Liked,
        Self::Progress,
        Self::Tags,
    ];
}

impl Action {
    /// What of its item the action changes:
    ///
    /// | Action                  | Fields                                     |
    /// | ----------------------- | ------------------------------------------ |
    /// | `Save`, `Upload`        | the place, the time it was saved, the tags |
    /// | `Move`                  | the place                                  |
    /// | `Like`                  | the like                                   |
    /// | `Progress`              | the progress                               |
    /// | `AddTag`, `RemoveTag`   | the tags                                   |
    /// | `Delete`                | all                                        |
    /// | on a tag or on a folder | none                                       |
    ///
    /// A save is here for a URL that the account already has: it sends the
    /// bookmark back to the top of To Read, or to the place it names, and adds
    /// its tags.
    pub fn fields(&self) -> &'static [Field] {
        match self {
            Self::Save { .. } | Self::Upload { .. } => &[Field::Place, Field::SavedAt, Field::Tags],
            Self::Move { .. } => &[Field::Place],
            Self::Like { .. } => &[Field::Liked],
            Self::Progress { .. } => &[Field::Progress],
            Self::AddTag { .. } | Self::RemoveTag { .. } => &[Field::Tags],
            Self::Delete { .. } => &Field::ALL,
            Self::CreateTag { .. }
            | Self::RenameTag { .. }
            | Self::CreateFolder { .. }
            | Self::DeleteFolder { .. }
            | Self::ReorderFolders {} => &[],
        }
    }

    /// The local id of the item it is on, if it is on one.
    pub fn item(&self) -> Option<ItemId> {
        match self {
            Self::Save { item, .. }
            | Self::Upload { item, .. }
            | Self::Move { item, .. }
            | Self::Like { item, .. }
            | Self::Progress { item, .. }
            | Self::AddTag { item, .. }
            | Self::RemoveTag { item, .. }
            | Self::Delete { item, .. } => Some(*item),
            Self::CreateTag { .. }
            | Self::RenameTag { .. }
            | Self::CreateFolder { .. }
            | Self::DeleteFolder { .. }
            | Self::ReorderFolders {} => None,
        }
    }

    /// Whether it deletes this folder of the account, which the pull then does
    /// not bring back: the one with its id, or with its title while nobody
    /// knows the id.
    pub fn deletes_folder(&self, theirs: &remote::Folder) -> bool {
        match self {
            Self::DeleteFolder {
                remote_id: Some(id),
                ..
            } => *id == theirs.id,
            Self::DeleteFolder {
                remote_id: None,
                title,
                ..
            } => push::same_name(title, &theirs.title),
            _ => false,
        }
    }

    /// The columns `action` and `data` of its row.
    pub fn encode(&self) -> Result<(String, String), LibraryError> {
        let columns = serde_json::to_value(self)
            .and_then(serde_json::from_value::<Columns>)
            .map_err(|error| rusqlite::Error::ToSqlConversionFailure(error.into()))?;
        Ok((columns.action, columns.data.to_string()))
    }

    /// The action of a row, from its columns `action` and `data`.
    ///
    /// [`LibraryError::InvalidData`] when they are not of an action: the row
    /// is damaged, or of another version of Lectern.
    pub fn decode(action: &str, data: &str) -> Result<Self, LibraryError> {
        // The errors are dropped: they can quote the data.
        serde_json::from_str::<Value>(data)
            .and_then(|data| serde_json::from_value(json!({ "action": action, "data": data })))
            .map_err(|_| LibraryError::InvalidData)
    }
}

#[expect(clippy::trivially_copy_pass_by_ref, reason = "serde gives a reference")]
fn is_zero(count: &u32) -> bool {
    *count == 0
}

/// An [`Action`] as serde writes it.
#[derive(Deserialize)]
struct Columns {
    action: String,
    data: Value,
}

// The local ids as their integers: the library's types have no serde.

#[derive(Serialize, Deserialize)]
#[serde(remote = "ItemId")]
struct LocalItem(i64);

#[derive(Serialize, Deserialize)]
#[serde(remote = "FolderId")]
struct LocalFolder(i64);

#[derive(Serialize, Deserialize)]
#[serde(remote = "TagId")]
struct LocalTag(i64);

// --- What the user does -----------------------------------------------------

/// What came of a [`save`] or an [`upload`].
#[derive(Debug, PartialEq, Eq)]
pub enum Saved {
    /// The article is in To Read, or in the place it was given.
    New { item: ItemId, undo: Unsave },
    /// An article with this URL was already there, in this place, and nothing
    /// changed.
    Already { item: ItemId, place: Place },
}

/// A plain text or Markdown file to send.
#[derive(Debug, Clone, Copy)]
pub struct File<'a> {
    pub name: &'a str,
    pub bytes: &'a [u8],
}

/// Saves the URL of `item`, which goes to Instapaper too when To Read goes
/// along with it, unless the user wants it `only_here`. The residence and the
/// remote id of `item` do not count.
///
/// The save is not sent before `not_before`, so that an undo can come first
/// and leave no trace there.
///
/// Fails with [`LibraryError::LocalFolder`] when the article goes to
/// Instapaper and its folder does not (DEC-052).
pub fn save(
    transaction: &Transaction<'_>,
    item: &NewItem,
    only_here: bool,
    now: Timestamp,
    not_before: Option<Timestamp>,
) -> Result<Saved, LibraryError> {
    let Some(url) = item.url.as_deref() else {
        tracing::warn!("a save has no URL");
        return Err(LibraryError::Statement);
    };
    if let Some(there) = items::find_by_url(transaction, url)? {
        return Ok(Saved::Already {
            item: there.id,
            place: Place::from(&there),
        });
    }
    store(transaction, item, None, only_here, now, not_before)
}

/// Keeps the article of a file in To Read, and sends the file to Instapaper
/// when To Read goes along with it. Otherwise as [`save`].
pub fn upload(
    transaction: &Transaction<'_>,
    item: &NewItem,
    file: File<'_>,
    now: Timestamp,
    not_before: Option<Timestamp>,
) -> Result<Saved, LibraryError> {
    store(transaction, item, Some(file), false, now, not_before)
}

fn store(
    transaction: &Transaction<'_>,
    item: &NewItem,
    file: Option<File<'_>>,
    only_here: bool,
    now: Timestamp,
    not_before: Option<Timestamp>,
) -> Result<Saved, LibraryError> {
    let goes = !only_here && account::is_syncing(transaction)?;
    let residence = if goes {
        Residence::Instapaper
    } else {
        Residence::Local
    };
    let item = NewItem {
        residence,
        remote_id: None,
        ..item.clone()
    };
    let (id, _) = items::upsert(transaction, &item)?;
    if goes {
        queue_whole(transaction, id, file, now, not_before)?;
    }
    Ok(Saved::New {
        item: id,
        undo: Unsave::of(id, undo::proved(transaction, now)?),
    })
}

/// Sends an article that is only in Lectern to Instapaper, with its place, its
/// tags, its like and its progress: one saved with the switch off, or one that
/// Instapaper had refused. Says whether it goes: it does not while To Read is
/// not going along with Instapaper, nor when it lives there already.
///
/// `file` is for an article with no URL. Fails with
/// [`LibraryError::LocalFolder`] when its folder is only in Lectern.
pub fn send(
    transaction: &Transaction<'_>,
    item: ItemId,
    file: Option<File<'_>>,
    now: Timestamp,
) -> Result<bool, LibraryError> {
    let stored = items::get(transaction, item)?;
    if stored.residence == Residence::Instapaper || !account::is_syncing(transaction)? {
        return Ok(false);
    }
    if stored.url.is_none() && file.is_none() {
        tracing::warn!("an article with no URL was sent without its file");
        return Err(LibraryError::Statement);
    }
    items::set_on_instapaper(transaction, item, None)?;
    queue_whole(transaction, item, file, now, None)?;
    Ok(true)
}

/// Queues the save of an item that Instapaper does not have, and then all that
/// the save alone would not say of it.
fn queue_whole(
    transaction: &Transaction<'_>,
    id: ItemId,
    file: Option<File<'_>>,
    now: Timestamp,
    not_before: Option<Timestamp>,
) -> Result<(), LibraryError> {
    let item = items::get(transaction, id)?;
    let action = match file {
        Some(file) => Action::Upload {
            item: id,
            file_name: file.name.to_owned(),
        },
        None => Action::Save {
            item: id,
            url: None,
            refused: 0,
        },
    };
    let row = queue::add(transaction, &action, Some((id, None)), now, not_before)?;
    if let Some(file) = file {
        queue::attach(transaction, row, Some(file.bytes))?;
    }
    let to = Destination::of(Place::from(&item));
    let mut rest = vec![
        Action::Move { item: id, to },
        Action::Like {
            item: id,
            liked: item.liked,
        },
    ];
    rest.extend(item.progress.map(|progress| Action::Progress {
        item: id,
        progress: sent_progress(progress),
    }));
    let tags = tags::of_item(transaction, id)?;
    rest.extend(tags.iter().map(|tag| Action::AddTag {
        item: id,
        tag: queue::queued(tag),
    }));
    for action in rest {
        queue::add_on_item(transaction, &item, &action, now)?;
    }
    Ok(())
}

fn sent_progress(progress: Progress) -> remote::Progress {
    remote::Progress {
        percentage: progress.percentage,
        timestamp: progress.timestamp,
    }
}

impl Destination {
    /// The one place of an article. Instapaper could still send one that is in
    /// the Archive and in a folder: then it is in the folder.
    fn of(place: Place) -> Self {
        match place {
            Place {
                folder_id: Some(folder),
                ..
            } => Self::Folder(folder),
            Place { archived: true, .. } => Self::Archive,
            Place { .. } => Self::Inbox,
        }
    }

    fn place(self) -> Place {
        Place {
            archived: self == Self::Archive,
            folder_id: match self {
                Self::Folder(folder) => Some(folder),
                Self::Inbox | Self::Archive => None,
            },
        }
    }
}

/// Archives an article, puts it in a folder or takes it back to To Read.
/// Answers the place it had, for [`put_back`].
pub fn move_item(
    transaction: &Transaction<'_>,
    item: ItemId,
    to: Destination,
    now: Timestamp,
) -> Result<Place, LibraryError> {
    let before = items::set_place(transaction, item, to.place())?;
    queue_on(transaction, &Action::Move { item, to }, item, now)?;
    Ok(before)
}

/// Undoes a [`move_item`]. Fails with [`LibraryError::NotFound`] when the
/// folder is gone.
pub fn put_back(
    transaction: &Transaction<'_>,
    item: ItemId,
    place: Place,
    now: Timestamp,
) -> Result<(), LibraryError> {
    items::set_place(transaction, item, place)?;
    let to = Destination::of(place);
    queue_on(transaction, &Action::Move { item, to }, item, now)
}

/// Puts an article in Favorites, or takes it out.
pub fn like(
    transaction: &Transaction<'_>,
    item: ItemId,
    liked: bool,
    now: Timestamp,
) -> Result<(), LibraryError> {
    items::set_liked(transaction, item, liked)?;
    queue_on(transaction, &Action::Like { item, liked }, item, now)
}

/// Records how far the reader has got in an article.
pub fn record_progress(
    transaction: &Transaction<'_>,
    item: ItemId,
    progress: Progress,
    now: Timestamp,
) -> Result<(), LibraryError> {
    items::set_progress(transaction, item, progress)?;
    let action = Action::Progress {
        item,
        progress: sent_progress(progress),
    };
    queue_on(transaction, &action, item, now)
}

/// Puts a tag on an article.
pub fn add_tag(
    transaction: &Transaction<'_>,
    item: ItemId,
    tag: TagId,
    now: Timestamp,
) -> Result<(), LibraryError> {
    tags::add_to_item(transaction, item, tag)?;
    let tag = queue::queued(&tags::get(transaction, tag)?);
    queue_on(transaction, &Action::AddTag { item, tag }, item, now)
}

/// Takes a tag off an article.
pub fn remove_tag(
    transaction: &Transaction<'_>,
    item: ItemId,
    tag: TagId,
    now: Timestamp,
) -> Result<(), LibraryError> {
    tags::remove_from_item(transaction, item, tag)?;
    let tag = queue::queued(&tags::get(transaction, tag)?);
    queue_on(transaction, &Action::RemoveTag { item, tag }, item, now)
}

/// Queues an action on an item, if it lives on Instapaper: also while nothing
/// goes there, as it waits (DEC-056).
fn queue_on(
    transaction: &Transaction<'_>,
    action: &Action,
    item: ItemId,
    now: Timestamp,
) -> Result<(), LibraryError> {
    let item = items::get(transaction, item)?;
    if item.residence == Residence::Instapaper {
        queue::add_on_item(transaction, &item, action, now)?;
    }
    Ok(())
}

/// Creates a tag, on Instapaper too when To Read goes along with it.
/// Otherwise it goes there with the first article that gets it.
pub fn create_tag(
    transaction: &Transaction<'_>,
    name: &str,
    now: Timestamp,
) -> Result<TagId, LibraryError> {
    let id = tags::create(transaction, name)?;
    if account::is_syncing(transaction)? {
        let tag = queue::queued(&tags::get(transaction, id)?);
        queue::add(transaction, &Action::CreateTag { tag }, None, now, None)?;
    }
    Ok(id)
}

/// Renames a tag, and says whether its name changed. One that Instapaper
/// never heard of is renamed only here.
pub fn rename_tag(
    transaction: &Transaction<'_>,
    tag: TagId,
    name: &str,
    now: Timestamp,
) -> Result<bool, LibraryError> {
    if !tags::rename(transaction, tag, name)? {
        return Ok(false);
    }
    let renamed = tags::get(transaction, tag)?;
    // With no id yet, a row in the queue may have gone out with the old name.
    if renamed.remote_id.is_some() || queue::has_tag(transaction, tag)? {
        let action = Action::RenameTag {
            tag: queue::queued(&renamed),
        };
        // The rename that is there stays where it is, with the new name: a tag
        // that is put on after it, by the name that the tag had, must go after
        // it, and not before a rename that was queued again after it.
        let older = queue::named(transaction, "rename_tag")?
            .into_iter()
            .find(|row| matches!(&row.action, Some(Action::RenameTag { tag: queued }) if queued.id == tag));
        match older {
            Some(row) => queue::rewrite(transaction, row.id, &action)?,
            None => {
                queue::add(transaction, &action, None, now, None)?;
            }
        }
    }
    Ok(true)
}

/// Creates a folder, which lives on Instapaper when To Read goes along with
/// it, and takes its articles at once.
pub fn create_folder(
    transaction: &Transaction<'_>,
    title: &str,
    now: Timestamp,
) -> Result<Folder, LibraryError> {
    let goes = account::is_syncing(transaction)?;
    let residence = if goes {
        Residence::Instapaper
    } else {
        Residence::Local
    };
    let folder = folders::create(transaction, title, residence)?;
    if goes {
        let action = Action::CreateFolder { folder: folder.id };
        queue::add(transaction, &action, None, now, None)?;
    }
    Ok(folder)
}

/// Puts the folders in this order, as [`folders::reorder`] does.
pub fn reorder_folders(
    transaction: &Transaction<'_>,
    order: &[FolderId],
    now: Timestamp,
) -> Result<(), LibraryError> {
    folders::reorder(transaction, order)?;
    queue_order(transaction, now)
}

/// Queues the order of the folders, if some live on Instapaper.
fn queue_order(connection: &Connection, now: Timestamp) -> Result<(), LibraryError> {
    let folders = folders::list(connection)?;
    let lives_there = |folder: &Folder| folder.residence == Residence::Instapaper;
    if folders.iter().any(lives_there) {
        for older in queue::named(connection, "reorder_folders")? {
            queue::remove(connection, older.id)?;
        }
        queue::add(connection, &Action::ReorderFolders {}, None, now, None)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::connection::Library;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    const ITEM: ItemId = ItemId(3);

    type Stored = (Action, &'static str, &'static str);

    /// Every action, with the row it is stored as. The rows are in the users'
    /// files: a change here breaks the actions that wait in them.
    fn stored() -> Result<Vec<Stored>, jiff::Error> {
        let mut stored = on_an_item()?;
        stored.extend(on_the_tags_of_an_item());
        stored.extend(on_the_lists());
        Ok(stored)
    }

    fn on_an_item() -> Result<Vec<Stored>, jiff::Error> {
        let item = ITEM;
        let save = |url: Option<&str>, refused| Action::Save {
            item,
            url: url.map(str::to_owned),
            refused,
        };
        let delete = |url: Option<&str>| Action::Delete {
            item,
            url: url.map(str::to_owned),
        };
        let move_to = |to| Action::Move { item, to };
        let upload = Action::Upload {
            item,
            file_name: "notes.md".to_owned(),
        };
        let progress = Action::Progress {
            item,
            progress: remote::Progress {
                percentage: 0.25,
                timestamp: Timestamp::from_second(1_767_225_600)?,
            },
        };
        Ok(vec![
            (save(None, 0), "save", r#"{"item":3}"#),
            (
                save(Some("https://example.org/"), 2),
                "save",
                r#"{"item":3,"refused":2,"url":"https://example.org/"}"#,
            ),
            (upload, "upload", r#"{"file_name":"notes.md","item":3}"#),
            (
                move_to(Destination::Inbox),
                "move",
                r#"{"item":3,"to":"inbox"}"#,
            ),
            (
                move_to(Destination::Archive),
                "move",
                r#"{"item":3,"to":"archive"}"#,
            ),
            (
                move_to(Destination::Folder(FolderId(7))),
                "move",
                r#"{"item":3,"to":{"folder":7}}"#,
            ),
            (
                Action::Like { item, liked: true },
                "like",
                r#"{"item":3,"liked":true}"#,
            ),
            (
                progress,
                "progress",
                r#"{"item":3,"progress":{"percentage":0.25,"timestamp":1767225600}}"#,
            ),
            (delete(None), "delete", r#"{"item":3}"#),
            (
                delete(Some("https://example.org/")),
                "delete",
                r#"{"item":3,"url":"https://example.org/"}"#,
            ),
        ])
    }

    /// A tag that Instapaper has, or one that it has not.
    fn tag(remote_id: Option<remote::TagId>) -> QueuedTag {
        QueuedTag {
            id: TagId(5),
            name: "Rust".to_owned(),
            remote_id,
        }
    }

    fn on_the_tags_of_an_item() -> Vec<Stored> {
        let item = ITEM;
        let new = tag(None);
        let known = tag(Some(remote::TagId(50)));
        vec![
            (
                Action::AddTag { item, tag: new },
                "add_tag",
                r#"{"item":3,"tag":{"id":5,"name":"Rust"}}"#,
            ),
            (
                Action::RemoveTag { item, tag: known },
                "remove_tag",
                r#"{"item":3,"tag":{"id":5,"name":"Rust","remote_id":50}}"#,
            ),
        ]
    }

    fn on_the_lists() -> Vec<Stored> {
        let new = tag(None);
        let known = tag(Some(remote::TagId(50)));
        let folder = FolderId(7);
        let delete = |remote_id| Action::DeleteFolder {
            folder,
            title: "Work".to_owned(),
            remote_id,
        };
        vec![
            (
                Action::CreateTag { tag: new },
                "create_tag",
                r#"{"tag":{"id":5,"name":"Rust"}}"#,
            ),
            (
                Action::RenameTag { tag: known },
                "rename_tag",
                r#"{"tag":{"id":5,"name":"Rust","remote_id":50}}"#,
            ),
            (
                Action::CreateFolder { folder },
                "create_folder",
                r#"{"folder":7}"#,
            ),
            (
                delete(None),
                "delete_folder",
                r#"{"folder":7,"title":"Work"}"#,
            ),
            (
                delete(Some(remote::FolderId(70))),
                "delete_folder",
                r#"{"folder":7,"remote_id":70,"title":"Work"}"#,
            ),
            (Action::ReorderFolders {}, "reorder_folders", "{}"),
        ]
    }

    #[test]
    fn an_action_is_stored_as_its_name_and_its_data() -> TestResult {
        for (action, name, data) in stored()? {
            assert_eq!(action.encode()?, (name.to_owned(), data.to_owned()));
            assert_eq!(Action::decode(name, data)?, action);
        }
        Ok(())
    }

    #[tokio::test]
    async fn a_row_of_the_table_holds_every_action() -> TestResult {
        let library = Library::open_in_memory().await?;
        let actions: Vec<Action> = stored()?.into_iter().map(|(action, ..)| action).collect();
        let expected = actions.clone();
        let read = library
            .call(move |connection| {
                for action in &actions {
                    connection.execute(
                        "INSERT INTO outbox (action, data, created_at) VALUES (?1, ?2, 0)",
                        action.encode()?,
                    )?;
                }
                let mut rows = connection.prepare("SELECT action, data FROM outbox ORDER BY id")?;
                let rows = rows.query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })?;
                rows.map(|row| {
                    let (action, data) = row?;
                    Action::decode(&action, &data)
                })
                .collect::<Result<Vec<_>, LibraryError>>()
            })
            .await?;
        assert_eq!(read, expected);
        Ok(())
    }

    #[test]
    fn a_row_of_no_action_is_refused() {
        let rows = [
            ("launch", r#"{"item":3}"#),
            ("save", "{}"),
            ("save", r#"{"item":"three"}"#),
            ("move", r#"{"item":3,"to":"nowhere"}"#),
            ("save", "not JSON"),
        ];
        for (action, data) in rows {
            assert_eq!(
                Action::decode(action, data),
                Err(LibraryError::InvalidData),
                "{action} {data}"
            );
        }
    }

    #[test]
    fn each_action_changes_its_fields() -> TestResult {
        let mut found: Vec<(&str, Vec<Field>)> = stored()?
            .iter()
            .map(|(action, name, _)| (*name, action.fields().to_vec()))
            .collect();
        found.dedup();
        let whole = Field::ALL.to_vec();
        let saved = vec![Field::Place, Field::SavedAt, Field::Tags];
        let expected = vec![
            ("save", saved.clone()),
            ("upload", saved),
            ("move", vec![Field::Place]),
            ("like", vec![Field::Liked]),
            ("progress", vec![Field::Progress]),
            ("delete", whole),
            ("add_tag", vec![Field::Tags]),
            ("remove_tag", vec![Field::Tags]),
            ("create_tag", vec![]),
            ("rename_tag", vec![]),
            ("create_folder", vec![]),
            ("delete_folder", vec![]),
            ("reorder_folders", vec![]),
        ];
        assert_eq!(found, expected);
        Ok(())
    }
}
