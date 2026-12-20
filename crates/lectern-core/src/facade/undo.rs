// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Undo: the list of what the user did since the app opened, kept in memory
//! (DEC-061).
//!
//! Every command that changes the library and can be taken back leaves an
//! entry here, with what it takes to take it back: the place an article was
//! in, the value of a switch, the whole of a deleted article. Ctrl+Z undoes
//! the last entry; a toast with an Undo button undoes the one it was shown
//! for, by its [`UndoId`]. Nothing is asked: undoing is not a question.
//!
//! The list is lost when the app closes, and a deleted article with it. The
//! one entry that outlives a moment is the disconnect of the account, which
//! holds the token in the keyring until the toast closes
//! ([`Core::finish_disconnect`](super::door::Door::finish_disconnect)).
//!
//! The list is bounded: a deleted article keeps its whole text in memory, and
//! an app that stays open for a month must not grow with it. The oldest entry
//! leaves when the list is full, and its [`UndoId`] is announced by
//! [`Event::UndoGone`](super::Event).

use std::collections::VecDeque;
use std::fmt;
use std::time::Duration;

use super::input::Destination;
use super::row::Placed;
use crate::library::types::{FolderId, ItemId, TagId};
use crate::sync::outbox::{Deleted, DeletedFolder, Trace, Unsave};

/// How long an undo is kept at hand in the queue of changes before it may go
/// to Instapaper. A courtesy of the queue, not a limit of Undo: after it, a
/// deleted article is still brought back, only with one more request.
pub const HOLD_BACK: Duration = Duration::from_secs(10);

/// How many entries the list keeps.
pub const CAPACITY: usize = 100;

/// One entry of the list, for the toast that offers its undo and for the
/// events that mention it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct UndoId(u64);

/// What the entry undoes, for the screen to word its toast ("Archived",
/// "Deleted", "Moved to Archive") and its menu ("Undo Archive").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UndoKind {
    /// A save of a URL or an upload of a file that made a new article.
    Save,
    /// An article went to this place.
    Move(Destination),
    /// An article was put in Favorites (`true`) or taken out.
    Like(bool),
    AddTag,
    RemoveTag,
    Delete,
    RenameFolder,
    DeleteFolder,
    ReorderFolders,
    RenameTag,
    /// The Instapaper account was disconnected.
    Disconnect,
}

/// What the undo of an entry came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UndoOutcome {
    /// Everything is as it was.
    Reverted,
    /// What was to be put back is there already (an article with the same URL
    /// came meanwhile). Nothing changed.
    AlreadyThere,
    /// Put back, but only in Lectern: Instapaper has no more of it, or the
    /// account is another one.
    OnlyHere,
    /// The article is back, with the id it had, its tags and its text, but
    /// Instapaper has a new bookmark of it: the delete had reached it, so the
    /// article was saved there again. The new bookmark has none of the
    /// highlights of the old one, and is at the top of the list, as the API
    /// takes no date. The screen can say so.
    SavedAgain,
    /// A save was not undone: the article may have been on Instapaper before
    /// it, and it stays.
    Kept,
    /// What the entry was about is gone, and so is the undo. The entry is
    /// out of the list all the same.
    Gone,
    /// The article is not as the command left it: it was changed since, here
    /// or on another device (it was moved again, liked or unliked, its tag
    /// taken off or put on). The undo would take that change away with the
    /// command, so nothing changes, and the article stays as it is now. It is
    /// given, with its place. The entry is out of the list.
    ChangedSince,
}

/// What `undo` and `undo_last` answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Undone {
    pub id: UndoId,
    pub kind: UndoKind,
    pub outcome: UndoOutcome,
    /// The article that was put back, or that the undo changed, to select it.
    pub item: Option<ItemId>,
    /// Where that article is now, with its folder's title: "Back in Work", "Back
    /// in To Read". `None` with `item`.
    pub place: Option<Placed>,
}

/// What undoing an entry does: the values that part B hands back to the
/// outbox (`outbox::undo_delete` and the like) or writes in the library.
///
/// Its `Debug` leaves out what is in it: a deleted article is the user's.
pub enum Step {
    /// `outbox::undo_save`, for the article that the save made: if the undo
    /// takes it away, it is the one that the screens are told has left.
    Unsave {
        item: ItemId,
        unsave: Unsave,
    },
    /// Put the article back in the place it was, by `outbox::put_back`.
    ///
    /// Each of the four steps that follow has the `trace` of what its command
    /// did to the queue: with it the undo takes the command's row out if it
    /// never left, and asks for the opposite only if it did. `None` queues the
    /// opposite always.
    Move {
        item: ItemId,
        /// Where the command put the article.
        to: Destination,
        before: crate::library::items::Place,
        trace: Option<Trace>,
    },
    Like {
        item: ItemId,
        before: bool,
        trace: Option<Trace>,
    },
    /// `created` is true when the command made the tag, as no tag had that
    /// name: the undo then takes the tag away too, if nothing else uses it.
    AddedTag {
        item: ItemId,
        tag: TagId,
        created: bool,
        trace: Option<Trace>,
    },
    /// The tag leaves with its name: a pull may take the tag away from the
    /// library before the undo, and the undo then makes it again.
    RemovedTag {
        item: ItemId,
        tag: TagId,
        name: String,
        trace: Option<Trace>,
    },
    /// `outbox::undo_delete`, and the choice to keep the article in Lectern
    /// that the deleted article had (`items.stays_local`), which a restored
    /// article does not carry.
    Delete {
        deleted: Box<Deleted>,
        stays_local: bool,
    },
    RenameFolder {
        folder: FolderId,
        before: String,
    },
    /// `outbox::undo_delete_folder`.
    DeleteFolder(Box<DeletedFolder>),
    ReorderFolders {
        before: Vec<FolderId>,
    },
    RenameTag {
        tag: TagId,
        before: String,
    },
    /// `account::undo_disconnect`.
    Disconnect,
}

impl fmt::Debug for Step {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            Self::Unsave { .. } => "Unsave",
            Self::Move { .. } => "Move",
            Self::Like { .. } => "Like",
            Self::AddedTag { .. } => "AddedTag",
            Self::RemovedTag { .. } => "RemovedTag",
            Self::Delete { .. } => "Delete",
            Self::RenameFolder { .. } => "RenameFolder",
            Self::DeleteFolder(_) => "DeleteFolder",
            Self::ReorderFolders { .. } => "ReorderFolders",
            Self::RenameTag { .. } => "RenameTag",
            Self::Disconnect => "Disconnect",
        };
        f.debug_struct("Step")
            .field("kind", &name)
            .finish_non_exhaustive()
    }
}

/// An entry of the list.
#[derive(Debug)]
pub struct Entry {
    pub id: UndoId,
    pub kind: UndoKind,
    pub step: Step,
}

/// An entry taken out of the list to be undone, and where it was, so that an
/// undo that fails puts it back where it was.
#[derive(Debug)]
pub struct Taken {
    pub entry: Entry,
    index: usize,
}

/// What [`UndoList::push`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pushed {
    pub id: UndoId,
    /// The oldest entry, which left because the list was full.
    pub evicted: Option<UndoId>,
}

/// The list: the newest entry last.
#[derive(Debug, Default)]
pub struct UndoList {
    entries: VecDeque<Entry>,
    next: u64,
}

impl UndoList {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds an entry, the newest.
    pub fn push(&mut self, kind: UndoKind, step: Step) -> Pushed {
        self.next += 1;
        let id = UndoId(self.next);
        self.entries.push_back(Entry { id, kind, step });
        let evicted = if self.entries.len() > CAPACITY {
            self.entries.pop_front().map(|entry| entry.id)
        } else {
            None
        };
        Pushed { id, evicted }
    }

    /// Takes out the newest entry.
    pub fn take_last(&mut self) -> Option<Taken> {
        let index = self.entries.len().checked_sub(1)?;
        let entry = self.entries.pop_back()?;
        Some(Taken { entry, index })
    }

    /// Takes out the entry `id`; `None` if it is not there (it was undone, or
    /// it left the list).
    pub fn take(&mut self, id: UndoId) -> Option<Taken> {
        let index = self.entries.iter().position(|entry| entry.id == id)?;
        let entry = self.entries.remove(index)?;
        Some(Taken { entry, index })
    }

    /// Puts back an entry that could not be undone, where it was, so that the
    /// user can try again.
    pub fn put_back(&mut self, taken: Taken) {
        let index = taken.index.min(self.entries.len());
        self.entries.insert(index, taken.entry);
    }

    /// Drops the entry `id`, if it is there: the account was connected again,
    /// and a disconnect cannot be undone any more. Whether it was there.
    pub fn forget(&mut self, id: UndoId) -> bool {
        self.take(id).is_some()
    }

    /// Drops every entry: another account replaced the first, and what is in
    /// the list is about articles that are gone.
    pub fn clear(&mut self) -> Vec<UndoId> {
        self.entries.drain(..).map(|entry| entry.id).collect()
    }

    /// Whether the entry `id` is in the list: whether `undo(id)` has something
    /// to undo. A toast whose entry left (undone, dropped, or the account was
    /// replaced) has none.
    pub fn contains(&self, id: UndoId) -> bool {
        self.entries.iter().any(|entry| entry.id == id)
    }

    /// What the entry `id` undoes, if it is in the list.
    pub fn kind_of(&self, id: UndoId) -> Option<UndoKind> {
        self.entries
            .iter()
            .find(|entry| entry.id == id)
            .map(|entry| entry.kind)
    }

    /// What Ctrl+Z would undo.
    pub fn last(&self) -> Option<(UndoId, UndoKind)> {
        self.entries.back().map(|entry| (entry.id, entry.kind))
    }

    /// The id of the entry that undoes the disconnect of the account, if the
    /// list has one.
    pub fn disconnect(&self) -> Option<UndoId> {
        self.entries
            .iter()
            .find(|entry| entry.kind == UndoKind::Disconnect)
            .map(|entry| entry.id)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn like(item: i64) -> (UndoKind, Step) {
        (
            UndoKind::Like(true),
            Step::Like {
                item: ItemId(item),
                before: false,
                trace: None,
            },
        )
    }

    fn push(list: &mut UndoList, item: i64) -> UndoId {
        let (kind, step) = like(item);
        list.push(kind, step).id
    }

    #[test]
    fn ctrl_z_takes_the_newest_entry_first() {
        let mut list = UndoList::new();
        let first = push(&mut list, 1);
        let second = push(&mut list, 2);
        assert_eq!(list.last(), Some((second, UndoKind::Like(true))));
        assert_eq!(list.take_last().map(|taken| taken.entry.id), Some(second));
        assert_eq!(list.take_last().map(|taken| taken.entry.id), Some(first));
        assert!(list.take_last().is_none());
        assert!(list.is_empty());
    }

    #[test]
    fn an_id_is_never_used_twice() {
        let mut list = UndoList::new();
        let first = push(&mut list, 1);
        list.take(first).expect("the entry");
        let second = push(&mut list, 1);
        assert_ne!(first, second);
        assert!(list.take(first).is_none(), "the old id names nothing");
    }

    #[test]
    fn an_entry_that_could_not_be_undone_goes_back_where_it_was() {
        let mut list = UndoList::new();
        let ids: Vec<UndoId> = (1..=4).map(|n| push(&mut list, n)).collect();
        let taken = list.take(ids[1]).expect("the second entry");
        assert_eq!(list.len(), 3);
        list.put_back(taken);
        let order: Vec<UndoId> = list.entries.iter().map(|entry| entry.id).collect();
        assert_eq!(order, ids);

        let taken = list.take_last().expect("the last");
        list.put_back(taken);
        assert_eq!(list.last().map(|(id, _)| id), Some(ids[3]));
    }

    #[test]
    fn an_entry_put_back_after_the_list_shrank_goes_to_the_end() {
        let mut list = UndoList::new();
        let ids: Vec<UndoId> = (1..=3).map(|n| push(&mut list, n)).collect();
        let taken = list.take(ids[2]).expect("the last entry");
        list.clear();
        list.put_back(taken);
        assert_eq!(list.len(), 1);
    }

    #[test]
    fn the_oldest_entry_leaves_when_the_list_is_full() {
        let mut list = UndoList::new();
        let first = push(&mut list, 0);
        for n in 1..i64::try_from(CAPACITY).expect("a small number") {
            assert_eq!(list.push(like(n).0, like(n).1).evicted, None);
        }
        assert_eq!(list.len(), CAPACITY);
        let pushed = list.push(like(999).0, like(999).1);
        assert_eq!(pushed.evicted, Some(first));
        assert_eq!(list.len(), CAPACITY);
        assert!(list.take(first).is_none());
    }

    #[test]
    fn clearing_says_which_entries_left() {
        let mut list = UndoList::new();
        let ids = [push(&mut list, 1), push(&mut list, 2)];
        assert_eq!(list.clear(), ids);
        assert!(list.is_empty());
        assert_eq!(list.last(), None);
    }

    #[test]
    fn the_disconnect_is_found_among_the_entries() {
        let mut list = UndoList::new();
        assert_eq!(list.disconnect(), None);
        push(&mut list, 1);
        let id = list.push(UndoKind::Disconnect, Step::Disconnect).id;
        push(&mut list, 2);
        assert_eq!(list.disconnect(), Some(id));
        assert!(list.forget(id));
        assert!(!list.forget(id));
        assert_eq!(list.disconnect(), None);
    }

    #[test]
    fn the_list_says_whether_an_entry_is_there_and_what_it_undoes() {
        let mut list = UndoList::new();
        let like = push(&mut list, 1);
        let disconnect = list.push(UndoKind::Disconnect, Step::Disconnect).id;
        assert!(list.contains(like) && list.contains(disconnect));
        assert_eq!(list.kind_of(like), Some(UndoKind::Like(true)));
        assert_eq!(list.kind_of(disconnect), Some(UndoKind::Disconnect));
        list.take(like).expect("the entry");
        assert!(!list.contains(like));
        assert_eq!(list.kind_of(like), None);
        // An entry that is out of the list while it is undone is not there.
        let taken = list.take(disconnect).expect("the entry");
        assert!(!list.contains(disconnect));
        list.put_back(taken);
        assert!(list.contains(disconnect));
    }

    #[test]
    fn a_removed_tag_keeps_its_name_and_hides_it() {
        let step = Step::RemovedTag {
            item: ItemId(1),
            tag: TagId(2),
            name: "Private plans".to_owned(),
            trace: None,
        };
        let shown = format!("{step:?}");
        assert!(shown.contains("RemovedTag"));
        assert!(!shown.contains("Private"));
    }

    #[test]
    fn a_step_shows_its_name_and_nothing_of_the_user() {
        let step = Step::RenameFolder {
            folder: FolderId(1),
            before: "Private plans".to_owned(),
        };
        let shown = format!("{step:?}");
        assert!(shown.contains("RenameFolder"));
        assert!(!shown.contains("Private"));
    }
}
