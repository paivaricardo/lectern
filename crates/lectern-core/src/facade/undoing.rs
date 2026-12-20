// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! `undo` and `undo_last`.
//!
//! Each takes its places in both queues in the method (the articles' first, so
//! that an undo called right after a command comes after it), and waits with
//! [`undo_turns`], which looks at the entry with the articles' place in hand:
//! an entry of an article keeps that place and lets the account's go; the
//! disconnect of the account lets the articles' go and waits for the account's.
//!
//! The entry is taken **by the id that the look saw**, never "the last one"
//! again: an account command may push or drop an entry between the look and the
//! take, and the undo must undo what it looked at or nothing. It leaves the
//! list when the undo starts (so a second Ctrl+Z takes the one before), and if
//! the undo fails it goes back where it was.
//!
//! What an entry undoes is one transaction, which reads what is there now: an
//! article that was deleted since, a folder that is gone, a tag that a pull
//! took away make the undo [`Gone`](UndoOutcome::Gone), and nothing changes.
//! What the command queued leaves the outbox with it when it surely never left
//! for Instapaper (its [`Trace`] is whole); otherwise the undo queues what puts
//! the article back, so what the account holds ends as the library does.

use std::sync::{Arc, Mutex};

use jiff::Timestamp;
use rusqlite::Transaction;

use super::app::{locked, Core};
use super::events::{Articles, Event};
use super::input::Destination;
use super::items::placed;
use super::order::undo_turns;
use super::row::Placed;
use super::task::Task;
use super::undo::{Step, UndoId, UndoKind, UndoOutcome, Undone};
use super::FacadeError;
use crate::instapaper::{ApiConnector, InstapaperApi};
use crate::library::types::{ItemId, TagId};
use crate::library::{folders, items, tags, LibraryError};
use crate::secrets::SecretStore;
use crate::sync::outbox::{self, Action, Restored, RestoredFolder, Trace, Unsaved};

/// What undoing a step of an article, a folder or a tag came to.
struct Unwound {
    outcome: UndoOutcome,
    item: Option<ItemId>,
    place: Option<Placed>,
    /// What to say, once the transaction is committed.
    events: Vec<Event>,
}

impl Unwound {
    /// The entry was about something that is gone, and nothing changed.
    fn gone() -> Self {
        Self::nothing(UndoOutcome::Gone)
    }

    fn nothing(outcome: UndoOutcome) -> Self {
        Self {
            outcome,
            item: None,
            place: None,
            events: Vec::new(),
        }
    }

    fn done(events: Vec<Event>) -> Self {
        Self {
            events,
            ..Self::nothing(UndoOutcome::Reverted)
        }
    }

    /// An article, where it is now.
    fn on(
        transaction: &Transaction<'_>,
        outcome: UndoOutcome,
        item: ItemId,
        events: Vec<Event>,
    ) -> Result<Self, LibraryError> {
        let place = placed(transaction, &items::get(transaction, item)?)?;
        Ok(Self {
            outcome,
            item: Some(item),
            place: Some(place),
            events,
        })
    }
}

fn changed(item: ItemId) -> Event {
    Event::Articles(Articles::Changed { items: vec![item] })
}

/// A missing article, folder or tag makes the undo [`Gone`](UndoOutcome::Gone).
fn or_gone(unwound: Result<Unwound, LibraryError>) -> Result<Unwound, LibraryError> {
    match unwound {
        Err(LibraryError::NotFound) => Ok(Unwound::gone()),
        other => other,
    }
}

/// A row of the queue that names a tag: its id, whether it was sent or may have
/// been, and the article it is about, if it is about one.
struct Naming {
    id: i64,
    sent: bool,
    item: Option<ItemId>,
}

/// The rows of the queue that name the tag. They are read by what they ask
/// (`Action`); only the table is the outbox's.
fn rows_naming(transaction: &Transaction<'_>, tag: TagId) -> Result<Vec<Naming>, LibraryError> {
    let rows = transaction
        .prepare("SELECT id, action, data, sent_at, attempts FROM outbox")?
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<i64>>(3)?,
                row.get::<_, u32>(4)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut naming = Vec::new();
    for (id, name, data, sent_at, attempts) in rows {
        let (queued, item) = match Action::decode(&name, &data) {
            Ok(Action::AddTag { tag, item } | Action::RemoveTag { tag, item }) => (tag, Some(item)),
            Ok(Action::CreateTag { tag } | Action::RenameTag { tag }) => (tag, None),
            _ => continue,
        };
        if queued.id == tag {
            naming.push(Naming {
                id,
                // A creation is marked when it leaves; a tag on an article is
                // not, and a try that failed may have reached Instapaper.
                sent: sent_at.is_some() || attempts > 0,
                item,
            });
        }
    }
    Ok(naming)
}

/// Whether Instapaper has heard of the tag, or may have: it has an id there,
/// or a row of the queue that names it was sent, and its answer is not known,
/// or the save of an article that a row names it for was sent, and the save
/// carries the tags of the rows that follow it. Asked before the undo changes
/// the queue, which puts a row in place of the one that it takes back and with
/// it the mark of what was sent.
fn instapaper_knows(transaction: &Transaction<'_>, tag: TagId) -> Result<bool, LibraryError> {
    if tags::get(transaction, tag)?.remote_id.is_some() {
        return Ok(true);
    }
    for naming in rows_naming(transaction, tag)? {
        let carried = match naming.item {
            Some(item) => outbox::save_may_carry(transaction, item)?,
            None => false,
        };
        if naming.sent || carried {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Takes away a tag that nothing uses any more, with the rows of the queue that
/// name it, so that none names a tag that is not there. A tag that an article
/// has stays.
fn forget_unused_tag(transaction: &Transaction<'_>, tag: TagId) -> Result<(), LibraryError> {
    if transaction
        .prepare("SELECT 1 FROM item_tags WHERE tag_id = ?1")?
        .exists([tag])?
    {
        return Ok(());
    }
    for naming in rows_naming(transaction, tag)? {
        transaction.execute("DELETE FROM outbox WHERE id = ?1", [naming.id])?;
    }
    transaction.execute("DELETE FROM tags WHERE id = ?1", [tag])?;
    Ok(())
}

/// Whether the article has the tag.
fn has_tag(transaction: &Transaction<'_>, item: ItemId, tag: TagId) -> Result<bool, LibraryError> {
    Ok(tags::of_item(transaction, item)?
        .iter()
        .any(|own| own.id == tag))
}

/// The answer of an undo whose article is not as the command left it: it
/// changes nothing, and gives the article and its place.
fn changed_since(transaction: &Transaction<'_>, item: ItemId) -> Result<Unwound, LibraryError> {
    Unwound::on(transaction, UndoOutcome::ChangedSince, item, Vec::new())
}

/// Whether the row of the command left, or may have: with no trace, it did.
fn trace_left(transaction: &Transaction<'_>, trace: Option<&Trace>) -> Result<bool, LibraryError> {
    trace.map_or(Ok(true), |trace| outbox::left(transaction, trace))
}

/// Takes the command's row out of the queue, if it never left. `true`: the
/// article is to be set back here and nothing is queued; `false`: the opposite
/// is to be queued, as the row may have been sent, or may be on its way, or
/// there is no trace.
fn taken_back(transaction: &Transaction<'_>, trace: Option<&Trace>) -> Result<bool, LibraryError> {
    match trace {
        Some(trace) => outbox::untrace(transaction, trace),
        None => Ok(false),
    }
}

/// Whether an undo that failed with `error` would fail the same on any later
/// try: the name that the old one needs is taken, or the folder is of the
/// other place now.
fn can_never_be_done(error: LibraryError) -> bool {
    matches!(
        error,
        LibraryError::Duplicate | LibraryError::LocalFolder | LibraryError::RemoteFolder
    )
}

/// Undoes `step`, in the transaction, and says what to tell.
fn unwind(
    transaction: &Transaction<'_>,
    step: &Step,
    now: Timestamp,
) -> Result<Unwound, LibraryError> {
    match step {
        Step::Unsave { item, unsave } => match outbox::undo_save(transaction, unsave, now)? {
            // The article left: there is nothing to select, and the screens
            // are told which one it was, and that its tags changed.
            Unsaved::Gone => Ok(Unwound::done(vec![
                Event::Articles(Articles::Removed { items: vec![*item] }),
                Event::Tags,
            ])),
            // It stays, and it is given to be selected. The outbox also says
            // it when there is no article, as it was deleted since: that is
            // gone, and nothing changed.
            Unsaved::Kept => or_gone(Unwound::on(
                transaction,
                UndoOutcome::Kept,
                *item,
                Vec::new(),
            )),
        },
        Step::Move { .. } | Step::Like { .. } => unwind_place(transaction, step, now),
        Step::AddedTag { .. } | Step::RemovedTag { .. } => unwind_tag(transaction, step, now),
        Step::Delete {
            deleted,
            stays_local,
        } => {
            let (outcome, item) = match outbox::undo_delete(transaction, deleted, now)? {
                Restored::Back { item, .. } => (UndoOutcome::Reverted, item),
                // The delete had reached Instapaper: a new save goes there, and
                // the screen says that its bookmark is a new one.
                Restored::SavedAgain { item, .. } => (UndoOutcome::SavedAgain, item),
                Restored::OnlyHere { item, .. } => (UndoOutcome::OnlyHere, item),
                Restored::Already { item, .. } => {
                    return Unwound::on(transaction, UndoOutcome::AlreadyThere, item, Vec::new());
                }
            };
            // A restored article does not carry the choice it had.
            items::set_stays_local(transaction, item, *stays_local)?;
            Unwound::on(transaction, outcome, item, vec![changed(item), Event::Tags])
        }
        Step::RenameFolder { .. }
        | Step::DeleteFolder(_)
        | Step::ReorderFolders { .. }
        | Step::RenameTag { .. } => unwind_lists(transaction, step, now),
        // The account's own: `undoing` does not come here.
        Step::Disconnect => Err(LibraryError::Statement),
    }
}

/// Undoes `step` in the transaction and says what it came to: how the tests
/// of the outbox, which make steps with the commands' own functions
/// ([`super::items::queue_move`] and the like), meet this undo.
#[cfg(test)]
pub(crate) fn undo_outcome(
    transaction: &Transaction<'_>,
    step: &Step,
    now: Timestamp,
) -> Result<UndoOutcome, LibraryError> {
    Ok(unwind(transaction, step, now)?.outcome)
}

/// Undoes a move or a like: only if the article is as the command left it.
fn unwind_place(
    transaction: &Transaction<'_>,
    step: &Step,
    now: Timestamp,
) -> Result<Unwound, LibraryError> {
    match step {
        Step::Move {
            item,
            to,
            before,
            trace,
        } => or_gone((|| {
            let stored = items::get(transaction, *item)?;
            // An article that is somewhere else than the command left it was
            // moved since, here or on another device: the undo would take that
            // move away with the command's.
            if Destination::of_item(&stored) != *to {
                return changed_since(transaction, *item);
            }
            if taken_back(transaction, trace.as_ref())? {
                items::set_place(transaction, *item, *before)?;
            } else {
                outbox::put_back(transaction, *item, *before, now)?;
            }
            Unwound::on(
                transaction,
                UndoOutcome::Reverted,
                *item,
                vec![changed(*item)],
            )
        })()),
        Step::Like {
            item,
            before,
            trace,
        } => or_gone((|| {
            if items::get(transaction, *item)?.liked == *before {
                return changed_since(transaction, *item);
            }
            if taken_back(transaction, trace.as_ref())? {
                items::set_liked(transaction, *item, *before)?;
            } else {
                outbox::like(transaction, *item, *before, now)?;
            }
            Unwound::on(
                transaction,
                UndoOutcome::Reverted,
                *item,
                vec![changed(*item)],
            )
        })()),
        _ => Err(LibraryError::Statement),
    }
}

/// Undoes the putting of a tag on an article, or the taking of it off.
fn unwind_tag(
    transaction: &Transaction<'_>,
    step: &Step,
    now: Timestamp,
) -> Result<Unwound, LibraryError> {
    match step {
        Step::AddedTag {
            item,
            tag,
            created,
            trace,
        } => or_gone((|| {
            items::get(transaction, *item)?;
            if !has_tag(transaction, *item, *tag)? {
                return changed_since(transaction, *item);
            }
            // The tag that the command made goes with its undo, unless
            // Instapaper may know it, or another article has it.
            let knows = *created
                && (trace_left(transaction, trace.as_ref())?
                    || instapaper_knows(transaction, *tag)?);
            if taken_back(transaction, trace.as_ref())? {
                tags::remove_from_item(transaction, *item, *tag)?;
            } else {
                outbox::remove_tag(transaction, *item, *tag, now)?;
            }
            if *created && !knows {
                forget_unused_tag(transaction, *tag)?;
            }
            Unwound::on(
                transaction,
                UndoOutcome::Reverted,
                *item,
                vec![changed(*item), Event::Tags],
            )
        })()),
        Step::RemovedTag {
            item,
            tag,
            name,
            trace,
        } => or_gone((|| {
            items::get(transaction, *item)?;
            // The tag may be gone, or be another by now (a pull merged it):
            // the name finds it, and if there is none it is made again.
            let (tag, trace) = match tags::get(transaction, *tag) {
                Ok(tag) => (tag.id, trace.as_ref()),
                // The rows that the command took the place of name the tag
                // that is gone: the opposite is queued instead.
                Err(LibraryError::NotFound) => match tags::find_by_name(transaction, name)? {
                    Some(tag) => (tag.id, None),
                    None => (outbox::create_tag(transaction, name, now)?, None),
                },
                Err(error) => return Err(error),
            };
            if has_tag(transaction, *item, tag)? {
                return changed_since(transaction, *item);
            }
            if taken_back(transaction, trace)? {
                tags::add_to_item(transaction, *item, tag)?;
            } else {
                outbox::add_tag(transaction, *item, tag, now)?;
            }
            Unwound::on(
                transaction,
                UndoOutcome::Reverted,
                *item,
                vec![changed(*item), Event::Tags],
            )
        })()),
        _ => Err(LibraryError::Statement),
    }
}

/// Undoes a step of the folders or the tags.
fn unwind_lists(
    transaction: &Transaction<'_>,
    step: &Step,
    now: Timestamp,
) -> Result<Unwound, LibraryError> {
    match step {
        Step::RenameFolder { folder, before } => or_gone((|| {
            folders::get(transaction, *folder)?;
            folders::rename(transaction, *folder, before)?;
            Ok(Unwound::done(vec![
                Event::Folders,
                Event::Articles(Articles::Unknown),
            ]))
        })()),
        Step::DeleteFolder(deleted) => {
            let outcome = match outbox::undo_delete_folder(transaction, deleted, now)? {
                RestoredFolder::Back { .. } => UndoOutcome::Reverted,
                RestoredFolder::OnlyHere { .. } => UndoOutcome::OnlyHere,
                RestoredFolder::Already { .. } => UndoOutcome::AlreadyThere,
            };
            Ok(Unwound {
                events: vec![Event::Folders, Event::Articles(Articles::Unknown)],
                ..Unwound::nothing(outcome)
            })
        }
        Step::ReorderFolders { before } => {
            // A folder that is gone is skipped, one made since keeps its place.
            outbox::reorder_folders(transaction, before, now)?;
            Ok(Unwound::done(vec![Event::Folders]))
        }
        Step::RenameTag { tag, before } => or_gone((|| {
            tags::get(transaction, *tag)?;
            if !outbox::rename_tag(transaction, *tag, before, now)? {
                return Ok(Unwound::nothing(UndoOutcome::AlreadyThere));
            }
            Ok(Unwound::done(vec![
                Event::Tags,
                Event::Articles(Articles::Unknown),
            ]))
        })()),
        // The others are `unwind`'s.
        _ => Err(LibraryError::Statement),
    }
}

impl<C, S> Core<C, S>
where
    C: ApiConnector + 'static,
    C::Api: InstapaperApi,
    S: SecretStore + 'static,
{
    pub(super) fn undo(&self, id: UndoId) -> Task<Undone> {
        self.undoing(Some(id), |undone| {
            undone.ok_or(FacadeError::Library(LibraryError::NotFound))
        })
    }

    pub(super) fn undo_last(&self) -> Task<Option<Undone>> {
        self.undoing(None, Ok)
    }

    /// The entry `id`, or the last one, undone. `finish` makes the answer
    /// from `None` (there was none) or from what was undone.
    fn undoing<T: Send + 'static>(
        &self,
        id: Option<UndoId>,
        finish: impl FnOnce(Option<Undone>) -> Result<T, FacadeError> + Send + 'static,
    ) -> Task<T> {
        let alive = match self.alive() {
            Ok(alive) => alive,
            Err(error) => return Task::ready(Err(error)),
        };
        let turns = self.inner.order.both();
        let library = match self.library() {
            Ok(library) => library,
            Err(error) => return Task::ready(Err(error)),
        };
        let core = self.clone();
        Task::spawn(&self.inner.runtime, async move {
            let _alive = alive;
            // What the look saw, for the take that comes after it.
            let seen = Arc::new(Mutex::new(None));
            let held = {
                let (listed, seen) = (core.clone(), Arc::clone(&seen));
                undo_turns(turns, move || {
                    let list = locked(&listed.inner.undo);
                    let entry = match id {
                        Some(id) => list.kind_of(id).map(|kind| (id, kind)),
                        None => list.last(),
                    };
                    *locked(&seen) = entry.map(|(id, _)| id);
                    entry
                        .filter(|(_, kind)| *kind == UndoKind::Disconnect)
                        .map(|(id, _)| id)
                })
                .await
            };
            let Some(entry) = *locked(&seen) else {
                return finish(None);
            };
            let Some(taken) = core.take_undo(Some(entry)) else {
                return finish(None);
            };
            let (id, kind) = (taken.entry.id, taken.entry.kind);
            if held.disconnect.is_some() {
                return match core.undo_disconnect(&held).await {
                    Ok(outcome) => finish(Some(Undone {
                        id,
                        kind,
                        outcome,
                        item: None,
                        place: None,
                    })),
                    Err(error) => {
                        core.put_back_undo(taken);
                        Err(error)
                    }
                };
            }
            let now = (core.inner.clock)();
            let (taken, result) = library
                .call(move |connection| {
                    let transaction = connection.transaction()?;
                    let result = unwind(&transaction, &taken.entry.step, now);
                    let result = match result {
                        Ok(unwound) => transaction.commit().map(|()| unwound).map_err(Into::into),
                        // The transaction is dropped: nothing it did stays.
                        Err(error) => Err(error),
                    };
                    Ok((taken, result))
                })
                .await?;
            match result {
                Ok(unwound) => {
                    for event in unwound.events {
                        core.publish(event);
                    }
                    core.queued();
                    finish(Some(Undone {
                        id,
                        kind,
                        outcome: unwound.outcome,
                        item: unwound.item,
                        place: unwound.place,
                    }))
                }
                Err(error) => {
                    // An undo that no later try can do (the name is taken, the
                    // folder is of the other place) leaves the list: it would
                    // answer the same each time and block the Ctrl+Z of every
                    // entry under it. A failure of the database may pass, and
                    // the entry goes back.
                    if !can_never_be_done(error) {
                        core.put_back_undo(taken);
                    }
                    Err(error.into())
                }
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tokio::time::timeout;

    use super::super::answer::Saved;
    use super::super::events::{Articles, Event};
    use super::super::input::{Address, Destination, Name, SaveTo};
    use super::super::items::support::{
        assert_queue_restored, assert_restored, drained, text, World,
    };
    use super::super::row::Placed;
    use super::super::undo::{Step, UndoId, UndoKind, UndoOutcome, Undone, CAPACITY};
    use super::super::FacadeError;
    use super::{can_never_be_done, trace_left};
    use crate::library::types::{FolderId, ItemId, Residence, TagId};
    use crate::library::{folders, items, tags, LibraryError};

    fn name(typed: &str) -> Name {
        Name::new(typed).expect("a name")
    }

    fn not_found() -> FacadeError {
        FacadeError::Library(LibraryError::NotFound)
    }

    async fn article(world: &World, item: ItemId) -> crate::library::types::Item {
        world.sql(move |c| items::get(c, item)).await
    }

    async fn tag_names(world: &World, item: ItemId) -> Vec<String> {
        world
            .sql(move |c| {
                Ok(tags::of_item(c, item)?
                    .into_iter()
                    .map(|t| t.name)
                    .collect())
            })
            .await
    }

    async fn tag_of(world: &World, typed: &str) -> TagId {
        world.core.create_tag(name(typed)).await.expect("a tag").id
    }

    async fn existing_tag(world: &World, typed: &'static str) -> TagId {
        world
            .sql(move |c| Ok(tags::find_by_name(c, typed)?.expect("a tag").id))
            .await
    }

    // --- the order -------------------------------------------------------------

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn undo_last_called_right_after_move_to_undoes_that_move() {
        for round in 0..200 {
            let world = World::new().await;
            let item = world.article(Residence::Local, 100).await;
            // Neither is waited for before the next is called, as a screen does.
            let moved = world.core.move_to(item, Destination::Archive);
            let undone = world.core.undo_last();
            moved.await.expect("moved").expect("an entry");
            let undone = undone.await.expect("undone").expect("an entry to undo");
            assert_eq!(
                undone.kind,
                UndoKind::Move(Destination::Archive),
                "round {round}"
            );
            assert_eq!(undone.outcome, UndoOutcome::Reverted);
            assert!(!article(&world, item).await.archived, "round {round}");
        }
    }

    #[tokio::test]
    async fn an_entry_that_is_not_in_the_list_is_not_found_and_nothing_to_undo_is_none() {
        let world = World::new().await;
        let item = world.article(Residence::Local, 100).await;
        assert_eq!(world.core.undo_last().await, Ok(None));
        let id = world
            .core
            .set_liked(item, true)
            .await
            .expect("liked")
            .expect("an entry");
        world.core.undo(id).await.expect("undone");
        assert_eq!(world.core.undo(id).await, Err(not_found()));
        assert_eq!(world.core.undo_last().await, Ok(None));
        assert!(!world.core.can_undo(id));
    }

    #[tokio::test]
    async fn the_second_undo_takes_the_entry_before_and_an_entry_asked_by_id_leaves_the_others() {
        let world = World::new().await;
        let item = world.article(Residence::Local, 100).await;
        let like = world
            .core
            .set_liked(item, true)
            .await
            .expect("liked")
            .expect("an entry");
        let archive = world
            .core
            .move_to(item, Destination::Archive)
            .await
            .expect("moved")
            .expect("an entry");
        let tag = world
            .core
            .add_tag(item, name("rust"))
            .await
            .expect("tagged")
            .expect("an entry");
        // By its id: the middle one; the others stay.
        let undone = world.core.undo(archive).await.expect("undone");
        assert_eq!(undone.id, archive);
        assert!(world.core.can_undo(like) && world.core.can_undo(tag));
        assert!(!article(&world, item).await.archived);
        // Ctrl+Z: the last, then the one before.
        let first = world.core.undo_last().await.expect("undone").expect("one");
        assert_eq!((first.id, first.kind), (tag, UndoKind::AddTag));
        let second = world.core.undo_last().await.expect("undone").expect("one");
        assert_eq!((second.id, second.kind), (like, UndoKind::Like(true)));
        assert_eq!(world.core.last_undo(), None);
        assert!(!article(&world, item).await.liked);
        assert_eq!(tag_names(&world, item).await, Vec::<String>::new());
    }

    // --- one case for each kind -----------------------------------------------

    #[tokio::test]
    async fn the_undo_of_a_move_says_where_the_article_is_with_the_title_of_its_folder() {
        let world = World::new().await;
        let item = world.article(Residence::Local, 100).await;
        let work = world.folder("Work", Residence::Local).await;
        world
            .core
            .move_to(item, Destination::Folder(work))
            .await
            .expect("moved");
        world
            .core
            .move_to(item, Destination::Archive)
            .await
            .expect("moved");
        let mut events = world.events().await;
        let undone = world.core.undo_last().await.expect("undone").expect("one");
        assert_eq!(undone.outcome, UndoOutcome::Reverted);
        assert_eq!(undone.item, Some(item));
        assert_eq!(
            undone.place,
            Some(Placed {
                destination: Destination::Folder(work),
                folder: Some("Work".to_owned())
            })
        );
        assert_eq!(article(&world, item).await.folder_id, Some(work));
        let seen = drained(&mut events).await;
        assert_eq!(seen.len(), 3, "{seen:?}");
        assert!(matches!(seen[0], Event::UndoGone(id) if id == undone.id));
        assert!(matches!(seen[1], Event::Undo(Some(UndoKind::Move(_)))));
        assert_eq!(
            seen[2],
            Event::Articles(Articles::Changed { items: vec![item] })
        );
    }

    #[tokio::test]
    async fn a_move_whose_folder_is_gone_is_gone_and_changes_nothing() {
        let world = World::new().await;
        let item = world.article(Residence::Local, 100).await;
        let work = world.folder("Work", Residence::Local).await;
        world
            .core
            .move_to(item, Destination::Folder(work))
            .await
            .expect("moved");
        let id = world
            .core
            .move_to(item, Destination::Archive)
            .await
            .expect("moved")
            .expect("an entry");
        world
            .sql(move |c| folders::delete(c, work).map(|_| ()))
            .await;
        let before = world.snapshot().await;
        let mut events = world.events().await;
        let undone = world.core.undo(id).await.expect("undone");
        assert_eq!(undone.outcome, UndoOutcome::Gone);
        assert_eq!(undone.item, None);
        assert_eq!(world.snapshot().await, before);
        let seen = drained(&mut events).await;
        assert!(
            !seen.iter().any(|event| matches!(event, Event::Articles(_))),
            "{seen:?}"
        );
        assert!(!world.core.can_undo(id), "the entry is gone all the same");
    }

    #[tokio::test]
    async fn a_move_of_an_article_that_was_deleted_is_gone() {
        let world = World::new().await;
        let item = world.article(Residence::Local, 100).await;
        let id = world
            .core
            .move_to(item, Destination::Archive)
            .await
            .expect("moved")
            .expect("an entry");
        world.sql(move |c| items::delete(c, item)).await;
        let undone = world.core.undo(id).await.expect("undone");
        assert_eq!(undone.outcome, UndoOutcome::Gone);
    }

    #[tokio::test]
    async fn a_like_and_a_tag_are_undone_and_a_removed_tag_that_a_pull_took_is_made_again() {
        let world = World::new().await;
        let item = world.article(Residence::Local, 100).await;
        world.core.set_liked(item, true).await.expect("liked");
        world.core.undo_last().await.expect("undone");
        assert!(!article(&world, item).await.liked);

        world
            .core
            .add_tag(item, name("rust"))
            .await
            .expect("tagged");
        let undone = world.core.undo_last().await.expect("undone").expect("one");
        assert_eq!(undone.outcome, UndoOutcome::Reverted);
        assert_eq!(tag_names(&world, item).await, Vec::<String>::new());

        world
            .core
            .add_tag(item, name("rust"))
            .await
            .expect("tagged");
        let tag = world.sql(|c| Ok(tags::list(c)?[0].tag.id)).await;
        world.core.remove_tag(item, tag).await.expect("removed");
        assert_eq!(tag_names(&world, item).await, Vec::<String>::new());
        // A pull took the tag away from the library.
        world
            .sql(move |c| {
                c.execute("DELETE FROM tags WHERE id = ?1", [tag])?;
                Ok(())
            })
            .await;
        let undone = world.core.undo_last().await.expect("undone").expect("one");
        assert_eq!(undone.outcome, UndoOutcome::Reverted);
        assert_eq!(tag_names(&world, item).await, ["rust"]);
        let now = world.sql(tags::list).await;
        assert_eq!(now.len(), 1, "made again, once");
    }

    #[tokio::test]
    async fn the_undo_of_a_removed_tag_that_a_pull_made_again_asks_for_the_tag_it_finds() {
        let world = World::connected().await;
        let item = world.article(Residence::Instapaper, 100).await;
        let tag = world
            .sql(move |c| {
                let tag = tags::create(c, "rust")?;
                tags::add_to_item(c, item, tag)?;
                Ok(tag)
            })
            .await;
        let removed = world
            .core
            .remove_tag(item, tag)
            .await
            .expect("removed")
            .expect("an entry");
        assert_eq!(rows_naming_tags(&world).await, ["remove_tag"]);
        // A pull took the tag away from the library and made it again, with
        // another id: the row of the command names a tag that is gone.
        world
            .sql(move |c| {
                c.execute("DELETE FROM tags WHERE id = ?1", [tag])?;
                tags::create(c, "rust")?;
                Ok(())
            })
            .await;
        let undone = world.core.undo(removed).await.expect("undone");
        assert_eq!(undone.outcome, UndoOutcome::Reverted);
        assert_eq!(tag_names(&world, item).await, ["rust"]);
        let queued = rows_naming_tags(&world).await;
        assert!(
            queued.iter().any(|action| action == "add_tag"),
            "{queued:?}"
        );
    }

    #[tokio::test]
    async fn a_delete_is_undone_with_its_tags_its_text_and_the_choice_to_stay_in_lectern() {
        let world = World::new().await;
        let item = world.article(Residence::Local, 100).await;
        world
            .core
            .add_tag(item, name("rust"))
            .await
            .expect("tagged");
        world
            .sql(move |c| {
                items::set_stays_local(c, item, true)?;
                crate::library::content::store(c, item, &text("Hello world"))
            })
            .await;
        let before = world.snapshot().await;
        let deleted = world.core.delete(item).await.expect("deleted");
        let mut events = world.events().await;
        let undone = world.core.undo(deleted).await.expect("undone");
        assert_eq!(undone.outcome, UndoOutcome::Reverted);
        assert_eq!(undone.item, Some(item));
        assert_eq!(
            undone.place,
            Some(Placed {
                destination: Destination::Inbox,
                folder: None
            })
        );
        assert_eq!(tag_names(&world, item).await, ["rust"]);
        assert!(world.sql(move |c| items::stays_local(c, item)).await);
        assert_restored(&before, &world.snapshot().await);
        let seen = drained(&mut events).await;
        assert!(seen.contains(&Event::Articles(Articles::Changed { items: vec![item] })));
        assert!(seen.contains(&Event::Tags));
    }

    #[tokio::test]
    async fn the_undo_of_a_delete_when_the_same_article_came_back_is_already_there() {
        let world = World::new().await;
        let item = world.article(Residence::Local, 100).await;
        let deleted = world.core.delete(item).await.expect("deleted");
        // The same address is saved again, meanwhile.
        let again = world.article(Residence::Local, 100).await;
        assert_ne!(again, item);
        let before = world.snapshot().await;
        let undone = world.core.undo(deleted).await.expect("undone");
        assert_eq!(undone.outcome, UndoOutcome::AlreadyThere);
        assert_eq!(undone.item, Some(again));
        assert_eq!(world.snapshot().await, before);
    }

    #[tokio::test]
    async fn the_undo_of_a_delete_that_reached_instapaper_brings_the_article_back_and_saves_it_again(
    ) {
        let world = World::connected().await;
        let item = world.article(Residence::Instapaper, 100).await;
        world
            .core
            .add_tag(item, name("rust"))
            .await
            .expect("tagged");
        world
            .sql(move |c| crate::library::content::store(c, item, &text("Hello world")))
            .await;
        let deleted = world.core.delete(item).await.expect("deleted");
        // The cycle sent the delete: no row waits for it.
        world
            .sql(|c| {
                c.execute("DELETE FROM outbox WHERE action LIKE '%delete%'", [])?;
                Ok(())
            })
            .await;
        let undone = world.core.undo(deleted).await.expect("undone");
        // The article is back, with the id it had, its tags and its text, but
        // Instapaper has a new bookmark of it: the screen says so.
        assert_eq!(undone.outcome, UndoOutcome::SavedAgain);
        assert_eq!(undone.item, Some(item));
        let back = article(&world, item).await;
        assert_eq!(
            back.remote_id, None,
            "its bookmark on Instapaper is a new one"
        );
        assert_eq!(tag_names(&world, item).await, ["rust"]);
        assert!(matches!(
            world
                .sql(move |c| crate::library::content::get(c, item))
                .await,
            crate::library::content::Text::Ready(_)
        ));
        let queued: Vec<String> = world
            .sql(|c| {
                Ok(c.prepare("SELECT action FROM outbox ORDER BY id")?
                    .query_map([], |row| row.get::<_, String>(0))?
                    .collect::<rusqlite::Result<_>>()?)
            })
            .await;
        assert!(queued.iter().any(|action| action == "save"), "{queued:?}");
        assert!(!queued.iter().any(|action| action.contains("delete")));
    }

    #[tokio::test]
    async fn the_undo_of_a_delete_that_reached_instapaper_of_an_article_with_no_address_is_only_here(
    ) {
        let world = World::connected().await;
        let item = world.article(Residence::Instapaper, 100).await;
        world
            .sql(move |c| {
                c.execute("UPDATE items SET url = NULL WHERE id = ?1", [item])?;
                Ok(())
            })
            .await;
        let deleted = world.core.delete(item).await.expect("deleted");
        world
            .sql(|c| {
                c.execute("DELETE FROM outbox WHERE action LIKE '%delete%'", [])?;
                Ok(())
            })
            .await;
        let undone = world.core.undo(deleted).await.expect("undone");
        assert_eq!(undone.outcome, UndoOutcome::OnlyHere);
        assert_eq!(article(&world, item).await.residence, Residence::Local);
    }

    #[tokio::test]
    async fn the_folders_and_the_tags_are_put_back_as_they_were() {
        let world = World::new().await;
        let a = world.folder("A", Residence::Local).await;
        let b = world.folder("B", Residence::Local).await;
        let c = world.folder("C", Residence::Local).await;
        let item = world.article(Residence::Local, 100).await;
        world
            .core
            .move_to(item, Destination::Folder(b))
            .await
            .expect("moved");
        let tag = tag_of(&world, "Rust").await;
        let before = world.snapshot().await;

        world
            .core
            .rename_folder(a, name("Alpha"))
            .await
            .expect("renamed");
        world
            .core
            .reorder_folders(vec![c, b, a])
            .await
            .expect("reordered");
        world.core.delete_folder(b).await.expect("deleted");
        world
            .core
            .rename_tag(tag, name("Crabs"))
            .await
            .expect("renamed");
        let mut events = world.events().await;
        let kinds = [
            UndoKind::RenameTag,
            UndoKind::DeleteFolder,
            UndoKind::ReorderFolders,
            UndoKind::RenameFolder,
        ];
        for kind in kinds {
            let undone = world.core.undo_last().await.expect("undone").expect("one");
            assert_eq!(undone.kind, kind);
            assert_eq!(undone.outcome, UndoOutcome::Reverted, "{kind:?}");
        }
        assert_restored(&before, &world.snapshot().await);
        assert_eq!(article(&world, item).await.folder_id, Some(b));
        let seen = drained(&mut events).await;
        assert!(seen.contains(&Event::Folders) && seen.contains(&Event::Tags));
        assert!(seen.contains(&Event::Articles(Articles::Unknown)));
    }

    #[tokio::test]
    async fn an_undo_that_fails_in_the_database_puts_the_entry_back_where_it_was() {
        let world = World::new().await;
        let item = world.article(Residence::Local, 100).await;
        let a = world.folder("A", Residence::Local).await;
        let first = world
            .core
            .set_liked(item, true)
            .await
            .expect("liked")
            .expect("an entry");
        let rename = world
            .core
            .rename_folder(a, name("B"))
            .await
            .expect("renamed");
        let last = world
            .core
            .move_to(item, Destination::Archive)
            .await
            .expect("moved")
            .expect("an entry");
        // The database fails on a title, as a disk that is full does: the
        // rename cannot go back now, and may later.
        world
            .sql(|c| {
                c.execute_batch(
                    "CREATE TRIGGER disk_full BEFORE UPDATE OF title ON folders
                     BEGIN SELECT RAISE(ABORT, 'disk full'); END",
                )?;
                Ok(())
            })
            .await;
        let mut events = world.events().await;
        let failed = world.core.undo(rename).await;
        assert!(
            matches!(&failed, Err(FacadeError::Library(error)) if !can_never_be_done(*error)),
            "{failed:?}"
        );
        assert!(world.core.can_undo(rename));
        assert_eq!(folders_title(&world, a).await, "B");
        // It is where it was: after the like, before the move.
        let undone = world.core.undo_last().await.expect("undone").expect("one");
        assert_eq!(undone.id, last);
        assert!(world.core.undo_last().await.is_err());
        // The failed one is still the last; the like is under it.
        assert_eq!(world.core.last_undo(), Some(UndoKind::RenameFolder));
        assert!(world.core.can_undo(first));
        let seen = drained(&mut events).await;
        assert!(seen.contains(&Event::Undo(Some(UndoKind::RenameFolder))));
        // The disk has room again: the same entry goes through.
        world
            .sql(|c| {
                c.execute_batch("DROP TRIGGER disk_full")?;
                Ok(())
            })
            .await;
        let undone = world.core.undo_last().await.expect("undone").expect("one");
        assert_eq!(undone.id, rename);
        assert_eq!(folders_title(&world, a).await, "A");
    }

    #[tokio::test]
    async fn an_undo_that_can_never_be_done_leaves_the_list_and_does_not_block_the_one_under_it() {
        let world = World::new().await;
        let item = world.article(Residence::Local, 100).await;
        let a = world.folder("A", Residence::Local).await;
        let like = world
            .core
            .set_liked(item, true)
            .await
            .expect("liked")
            .expect("an entry");
        let rename = world
            .core
            .rename_folder(a, name("B"))
            .await
            .expect("renamed");
        // Another folder takes the old name: the rename cannot go back.
        world.folder("A", Residence::Local).await;
        let mut events = world.events().await;
        assert_eq!(
            world.core.undo_last().await,
            Err(FacadeError::Library(LibraryError::Duplicate))
        );
        assert!(!world.core.can_undo(rename), "it does not go back");
        assert_eq!(folders_title(&world, a).await, "B");
        let seen = drained(&mut events).await;
        assert!(seen.contains(&Event::UndoGone(rename)), "{seen:?}");
        // The next Ctrl+Z takes the one under it, and is not the same error.
        let undone = world.core.undo_last().await.expect("undone").expect("one");
        assert_eq!(undone.id, like);
    }

    #[tokio::test]
    async fn the_undo_of_a_rename_of_a_tag_to_a_name_that_is_taken_leaves_the_list_too() {
        let world = World::new().await;
        let tag = tag_of(&world, "red").await;
        let rename = world
            .core
            .rename_tag(tag, name("blue"))
            .await
            .expect("renamed")
            .expect("an entry");
        tag_of(&world, "red").await;
        assert_eq!(
            world.core.undo(rename).await,
            Err(FacadeError::Library(LibraryError::Duplicate))
        );
        assert!(!world.core.can_undo(rename));
    }

    #[tokio::test]
    async fn the_undo_of_the_rename_of_a_folder_that_lives_on_instapaper_now_leaves_the_list() {
        let world = World::new().await;
        let a = world.folder("A", Residence::Local).await;
        let rename = world
            .core
            .rename_folder(a, name("B"))
            .await
            .expect("renamed");
        world
            .sql(move |c| {
                c.execute(
                    "UPDATE folders SET residence = 'instapaper', remote_id = 9 WHERE id = ?1",
                    [a],
                )?;
                Ok(())
            })
            .await;
        assert_eq!(
            world.core.undo(rename).await,
            Err(FacadeError::Library(LibraryError::RemoteFolder))
        );
        assert!(!world.core.can_undo(rename));
    }

    #[tokio::test]
    async fn the_undo_of_a_move_to_a_folder_that_only_lives_here_for_an_article_of_instapaper_leaves_the_list(
    ) {
        let world = World::new().await;
        let item = world.article(Residence::Local, 100).await;
        let local = world.folder("A", Residence::Local).await;
        world
            .core
            .move_to(item, Destination::Folder(local))
            .await
            .expect("moved");
        let archive = world
            .core
            .move_to(item, Destination::Archive)
            .await
            .expect("moved")
            .expect("an entry");
        // The article lives on Instapaper now, and cannot go back to the
        // folder that does not.
        world
            .sql(move |c| {
                c.execute(
                    "UPDATE items SET residence = 'instapaper', remote_id = 5 WHERE id = ?1",
                    [item],
                )?;
                Ok(())
            })
            .await;
        assert_eq!(
            world.core.undo(archive).await,
            Err(FacadeError::Library(LibraryError::LocalFolder))
        );
        assert!(!world.core.can_undo(archive));
    }

    async fn folders_title(world: &World, folder: FolderId) -> String {
        world.sql(move |c| Ok(folders::get(c, folder)?.title)).await
    }

    #[tokio::test]
    async fn the_hundred_and_first_entry_pushes_the_first_out_and_its_toast_is_told() {
        let world = World::new().await;
        let item = world.article(Residence::Local, 100).await;
        let first = world
            .core
            .set_liked(item, true)
            .await
            .expect("liked")
            .expect("an entry");
        let mut events = world.events().await;
        for step in 0..CAPACITY {
            world
                .core
                .set_liked(item, step % 2 == 1)
                .await
                .expect("liked");
        }
        assert!(!world.core.can_undo(first));
        let seen = drained(&mut events).await;
        assert!(seen.contains(&Event::UndoGone(first)));
        assert_eq!(world.core.undo(first).await, Err(not_found()));
    }

    // --- the library, as it was ---------------------------------------------------

    /// A small generator, so that a seed repeats the same run (no dependency).
    struct Dice(u64);

    impl Dice {
        fn new(seed: u64) -> Self {
            Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
        }

        fn below(&mut self, n: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            usize::try_from(self.0 % u64::try_from(n).expect("a small number")).expect("an index")
        }

        fn pick<T: Copy>(&mut self, from: &[T]) -> T {
            from[self.below(from.len())]
        }
    }

    /// Five articles (two on Instapaper when `connected`), folders, tags, texts
    /// and a choice to stay in Lectern, in a library that has no entry of undo.
    async fn seeded(connected: bool) -> World {
        let world = if connected {
            World::connected().await
        } else {
            World::new().await
        };
        let mut ids = Vec::new();
        for (step, residence) in [
            Residence::Local,
            Residence::Local,
            Residence::Local,
            Residence::Instapaper,
            Residence::Instapaper,
        ]
        .into_iter()
        .enumerate()
        {
            if connected || residence == Residence::Local {
                ids.push(
                    world
                        .article(residence, 100 + i64::try_from(step).expect("a step"))
                        .await,
                );
            }
        }
        world.folder("Alpha", Residence::Local).await;
        world.folder("Beta", Residence::Local).await;
        if connected {
            let remote = world.folder("Remote", Residence::Instapaper).await;
            world
                .sql(move |c| {
                    c.execute("UPDATE folders SET remote_id = 77 WHERE id = ?1", [remote])?;
                    Ok(())
                })
                .await;
        }
        let first = ids[0];
        let last = ids[ids.len() - 1];
        world
            .sql(move |c| {
                let one = tags::create(c, "red")?;
                let two = tags::create(c, "ocean")?;
                tags::create(c, "green")?;
                tags::create(c, "forest")?;
                tags::add_to_item(c, first, one)?;
                tags::add_to_item(c, last, one)?;
                tags::add_to_item(c, first, two)?;
                items::set_stays_local(c, first, true)?;
                for id in [first, last] {
                    crate::library::content::store(c, id, &text("Some text of the article"))?;
                }
                Ok(())
            })
            .await;
        world
    }

    /// One random command, with arguments from what is in the library now.
    /// An error that a command may answer is fine, and changes nothing.
    async fn random_command(world: &World, dice: &mut Dice, seed: u64) -> Option<UndoId> {
        let ids: Vec<ItemId> = world
            .sql(|c| {
                Ok(c.prepare("SELECT id FROM items ORDER BY id")?
                    .query_map([], |row| row.get(0))?
                    .collect::<rusqlite::Result<_>>()?)
            })
            .await;
        let folders: Vec<FolderId> = world
            .sql(|c| Ok(folders::list(c)?.into_iter().map(|f| f.id).collect()))
            .await;
        let tags: Vec<(TagId, String)> = world
            .sql(|c| {
                Ok(tags::list(c)?
                    .into_iter()
                    .map(|t| (t.tag.id, t.tag.name))
                    .collect())
            })
            .await;
        // Any tag may be renamed to a name that another one has, or that
        // `add_tag` may make: the tag that `add_tag` made is gone with its undo.
        let words = ["red", "green", "blue", "gold", "RED"];
        let folder_names = ["Alpha", "ALPHA", "Beta", "Gamma"];
        let tag_names = ["sky", "sea", "SKY", "ocean", "red", "gold"];
        let tags: Vec<TagId> = tags.into_iter().map(|(id, _)| id).collect();
        let renamable = tags.clone();
        let item = (!ids.is_empty()).then(|| dice.pick(&ids));
        let answer: Result<Option<UndoId>, FacadeError> = match (dice.below(9), item) {
            (0, Some(item)) => {
                let to = match dice.below(3) {
                    0 => Destination::Inbox,
                    1 => Destination::Archive,
                    _ if folders.is_empty() => Destination::Inbox,
                    _ => Destination::Folder(dice.pick(&folders)),
                };
                world.core.move_to(item, to).await
            }
            (1, Some(item)) => world.core.set_liked(item, dice.below(2) == 0).await,
            (2, Some(item)) => world.core.add_tag(item, name(dice.pick(&words))).await,
            (3, Some(item)) if !tags.is_empty() => {
                world.core.remove_tag(item, dice.pick(&tags)).await
            }
            (4, Some(item)) => world.core.delete(item).await.map(Some),
            (5, _) if !folders.is_empty() => world
                .core
                .rename_folder(dice.pick(&folders), name(dice.pick(&folder_names)))
                .await
                .map(Some),
            (6, _) if !folders.is_empty() => world
                .core
                .delete_folder(dice.pick(&folders))
                .await
                .map(Some),
            (7, _) if folders.len() > 1 => {
                let mut order = folders.clone();
                for round in 0..order.len() {
                    let other = dice.below(order.len());
                    order.swap(round, other);
                }
                world.core.reorder_folders(order).await.map(Some)
            }
            (8, _) if !renamable.is_empty() => {
                world
                    .core
                    .rename_tag(dice.pick(&renamable), name(dice.pick(&tag_names)))
                    .await
            }
            _ => Ok(None),
        };
        match answer {
            Ok(id) => id,
            Err(FacadeError::Library(
                LibraryError::LocalFolder
                | LibraryError::RemoteFolder
                | LibraryError::Duplicate
                | LibraryError::NotFound,
            )) => None,
            Err(error) => panic!("seed {seed}: a command failed: {error:?}"),
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn every_command_that_can_be_undone_leaves_the_library_as_it_was_after_its_undo() {
        for connected in [false, true] {
            for seed in 0..25_u64 {
                let world = seeded(connected).await;
                let mut dice = Dice::new(seed);
                for step in 0..30 {
                    // One in three stays done, so that the library moves on.
                    let keep = step % 3 == 2;
                    let before = world.snapshot().await;
                    let id = random_command(&world, &mut dice, seed).await;
                    let Some(id) = id else {
                        assert_eq!(
                            before,
                            world.snapshot().await,
                            "seed {seed}, step {step}: a command that did nothing changed something"
                        );
                        continue;
                    };
                    if keep {
                        continue;
                    }
                    let undone = world.core.undo(id).await.expect("undone");
                    assert_eq!(
                        undone.outcome,
                        UndoOutcome::Reverted,
                        "connected {connected}, seed {seed}, step {step}: {:?}",
                        undone.kind
                    );
                    let after = world.snapshot().await;
                    assert_restored(&before, &after);
                    // Nothing went to Instapaper, so the queue is the one it was.
                    if matches!(
                        undone.kind,
                        UndoKind::Move(_)
                            | UndoKind::Like(_)
                            | UndoKind::AddTag
                            | UndoKind::RemoveTag
                    ) {
                        assert_queue_restored(&before, &after);
                    }
                }
            }
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_random_run_of_commands_undone_from_the_end_leaves_the_library_as_it_was() {
        for connected in [false, true] {
            for seed in 0..40_u64 {
                let world = seeded(connected).await;
                let mut dice = Dice::new(1_000 + seed);
                let before = world.snapshot().await;
                let mut made = 0;
                for _ in 0..(3 + dice.below(10)) {
                    if random_command(&world, &mut dice, seed).await.is_some() {
                        made += 1;
                    }
                }
                let mut undone = 0;
                loop {
                    let next = world.core.last_undo();
                    let one = match world.core.undo_last().await {
                        Ok(Some(one)) => one,
                        Ok(None) => break,
                        Err(error) => panic!(
                            "connected {connected}, seed {seed}: the undo of {next:?} failed: {error:?}"
                        ),
                    };
                    assert_eq!(
                        one.outcome,
                        UndoOutcome::Reverted,
                        "connected {connected}, seed {seed}: {:?}",
                        one.kind
                    );
                    undone += 1;
                }
                assert_eq!(made, undone, "seed {seed}");
                assert_restored(&before, &world.snapshot().await);
            }
        }
    }

    // --- the queues ---------------------------------------------------------------

    #[tokio::test]
    async fn the_undo_of_an_article_does_not_wait_for_a_command_of_the_account() {
        let world = World::new().await;
        let item = world.article(Residence::Local, 100).await;
        let id = world
            .core
            .set_liked(item, true)
            .await
            .expect("liked")
            .expect("an entry");
        let account = world.core.inner.order.account().await;
        let undone = timeout(Duration::from_secs(5), world.core.undo(id))
            .await
            .expect("the undo does not wait for the account")
            .expect("undone");
        assert_eq!(undone.outcome, UndoOutcome::Reverted);
        drop(account);
    }

    #[tokio::test]
    async fn the_undo_of_a_disconnect_waits_for_the_account_and_holds_no_article_command_up() {
        let world = World::new().await;
        let item = world.article(Residence::Local, 100).await;
        let id = world.core.push_undo(UndoKind::Disconnect, Step::Disconnect);
        let account = world.core.inner.order.account().await;
        let undo = world.core.undo(id);
        // Articles go on: the undo let their queue go to wait for the account.
        timeout(Duration::from_secs(5), world.core.set_liked(item, true))
            .await
            .expect("an article command is not held up")
            .expect("liked");
        // And the undo is still waiting.
        let mut undo = Box::pin(undo);
        assert!(timeout(Duration::from_millis(100), &mut undo)
            .await
            .is_err());
        drop(account);
        let answer = timeout(Duration::from_secs(5), undo)
            .await
            .expect("the undo goes on once the account is free");
        // It was asked of the account, not run as a step of the library: this
        // entry has no account to give back, and the engine says so, and the
        // entry is put back, not lost.
        assert_eq!(answer.map(drop), Err(FacadeError::NotConnected));
        assert!(world.core.can_undo(id));
    }

    // --- nothing leaves the machine ---------------------------------------------------

    #[tokio::test]
    async fn no_undo_asks_instapaper_with_the_switch_off() {
        let world = World::connected().await;
        world.switch(false).await;
        let item = world.article(Residence::Local, 100).await;
        let folder = world.folder("A", Residence::Local).await;
        let two = world.folder("B", Residence::Local).await;
        let tag = tag_of(&world, "Rust").await;
        world.core.set_liked(item, true).await.expect("liked");
        world
            .core
            .move_to(item, Destination::Folder(folder))
            .await
            .expect("moved");
        world.core.add_tag(item, name("go")).await.expect("tagged");
        world.core.remove_tag(item, tag).await.expect("none");
        world
            .core
            .rename_folder(folder, name("C"))
            .await
            .expect("renamed");
        world
            .core
            .reorder_folders(vec![two, folder])
            .await
            .expect("reordered");
        world.core.delete_folder(two).await.expect("deleted");
        world
            .core
            .rename_tag(tag, name("Crabs"))
            .await
            .expect("renamed");
        world.core.delete(item).await.expect("deleted");
        while world.core.undo_last().await.expect("undone").is_some() {}
        assert_eq!(world.fake.calls(), []);
    }

    #[tokio::test]
    async fn an_undo_called_before_close_is_done_though_it_had_not_begun() {
        let world = World::new().await;
        let item = world.article(Residence::Local, 100).await;
        world
            .core
            .move_to(item, Destination::Archive)
            .await
            .expect("moved");
        let answer = world.core.undo_last();
        let (_, all_ended) = world.core.inner.life.close(Duration::from_secs(30)).await;
        assert!(all_ended);
        let undone = answer.await.expect("not refused").expect("an entry");
        assert_eq!(undone.outcome, UndoOutcome::Reverted);
    }

    #[tokio::test]
    async fn an_undo_called_before_a_command_runs_before_it_though_neither_had_begun() {
        let world = World::new().await;
        let one = world.article(Residence::Local, 100).await;
        let two = world.article(Residence::Local, 101).await;
        world
            .core
            .move_to(one, Destination::Archive)
            .await
            .expect("moved");
        // Both are called, in this order, on a runtime of one thread: the
        // undo is called first and so it takes the move of `one`, and not the
        // one that `two` makes.
        let undo = world.core.undo_last();
        let moving = world.core.move_to(two, Destination::Archive);
        let undone = undo.await.expect("undone").expect("an entry");
        moving.await.expect("moved");
        assert_eq!(undone.item, Some(one));
        assert!(!article(&world, one).await.archived);
        assert!(article(&world, two).await.archived);
    }

    #[tokio::test]
    async fn the_undo_of_a_removed_tag_that_the_article_has_again_is_changed_since() {
        let world = World::new().await;
        let item = world.article(Residence::Local, 100).await;
        world
            .core
            .add_tag(item, name("rust"))
            .await
            .expect("tagged");
        let tag = existing_tag(&world, "rust").await;
        let removed = world
            .core
            .remove_tag(item, tag)
            .await
            .expect("removed")
            .expect("an entry");
        world
            .core
            .add_tag(item, name("rust"))
            .await
            .expect("tagged");
        let before = world.snapshot().await;
        let undone = world.core.undo(removed).await.expect("undone");
        assert_eq!(undone.outcome, UndoOutcome::ChangedSince);
        assert_eq!(undone.item, Some(item));
        assert_eq!(tag_names(&world, item).await, ["rust"]);
        assert_eq!(before, world.snapshot().await, "nothing changed");
    }

    #[tokio::test]
    async fn the_undo_of_an_added_tag_that_the_article_no_longer_has_is_changed_since() {
        let world = World::new().await;
        let item = world.article(Residence::Local, 100).await;
        let added = world
            .core
            .add_tag(item, name("rust"))
            .await
            .expect("tagged")
            .expect("an entry");
        let tag = existing_tag(&world, "rust").await;
        world.core.remove_tag(item, tag).await.expect("removed");
        let before = world.snapshot().await;
        let undone = world.core.undo(added).await.expect("undone");
        assert_eq!(undone.outcome, UndoOutcome::ChangedSince);
        assert_eq!(undone.item, Some(item));
        assert_eq!(before, world.snapshot().await, "nothing changed");
    }

    // --- an undo does not take away what was changed since -----------------------

    /// The events of an undo that changed nothing: the entry is out and the
    /// next one is told, and no article is said to have changed.
    fn assert_only_the_list_moved(seen: &[Event], undone: &Undone) {
        assert!(
            seen.iter()
                .all(|event| matches!(event, Event::UndoGone(_) | Event::Undo(_))),
            "{seen:?}"
        );
        assert!(
            seen.contains(&Event::UndoGone(undone.id)),
            "the entry is not told gone: {seen:?}"
        );
    }

    #[tokio::test]
    async fn the_undo_of_a_move_of_an_article_that_was_moved_again_changes_nothing() {
        let world = World::new().await;
        let item = world.article(Residence::Local, 100).await;
        let work = world.folder("Work", Residence::Local).await;
        let first = world
            .core
            .move_to(item, Destination::Archive)
            .await
            .expect("moved")
            .expect("an entry");
        world
            .core
            .move_to(item, Destination::Folder(work))
            .await
            .expect("moved");
        let before = world.snapshot().await;
        let mut events = world.events().await;
        let undone = world.core.undo(first).await.expect("undone");
        assert_eq!(undone.outcome, UndoOutcome::ChangedSince);
        assert_eq!(undone.item, Some(item));
        assert_eq!(
            undone.place,
            Some(Placed {
                destination: Destination::Folder(work),
                folder: Some("Work".to_owned())
            })
        );
        assert_eq!(before, world.snapshot().await);
        assert!(!world.core.can_undo(first), "the entry is used up");
        assert_only_the_list_moved(&drained(&mut events).await, &undone);
    }

    #[tokio::test]
    async fn the_undo_of_a_like_of_an_article_that_was_unliked_since_changes_nothing() {
        let world = World::new().await;
        let item = world.article(Residence::Local, 100).await;
        let first = world
            .core
            .set_liked(item, true)
            .await
            .expect("liked")
            .expect("an entry");
        world.core.set_liked(item, false).await.expect("unliked");
        let before = world.snapshot().await;
        let mut events = world.events().await;
        let undone = world.core.undo(first).await.expect("undone");
        assert_eq!(undone.outcome, UndoOutcome::ChangedSince);
        assert_eq!(undone.item, Some(item));
        assert_eq!(before, world.snapshot().await);
        assert_only_the_list_moved(&drained(&mut events).await, &undone);
    }

    /// What a pull does once the rows of a command have been answered: the
    /// article is as another device left it.
    async fn the_phone_did(world: &World, change: &'static str) {
        world
            .sql(move |c| {
                c.execute("DELETE FROM outbox", [])?;
                c.execute_batch(change)?;
                Ok(())
            })
            .await;
    }

    #[tokio::test]
    async fn an_undo_does_not_take_away_what_another_device_did_to_the_article() {
        let cases: [(&str, &str); 4] = [
            ("move", "UPDATE items SET archived = 0, folder_id = 1"),
            ("like", "UPDATE items SET liked = 0"),
            ("add_tag", "DELETE FROM item_tags"),
            (
                "remove_tag",
                "INSERT INTO item_tags (item_id, tag_id) SELECT 1, id FROM tags",
            ),
        ];
        for (kind, change) in cases {
            let world = World::connected().await;
            let item = world.article(Residence::Instapaper, 100).await;
            assert_eq!(item, ItemId(1), "{kind}");
            let work = world.folder("Work", Residence::Instapaper).await;
            assert_eq!(work, FolderId(1), "{kind}");
            let entry = match kind {
                "move" => world.core.move_to(item, Destination::Archive).await,
                "like" => world.core.set_liked(item, true).await,
                "add_tag" => world.core.add_tag(item, name("rust")).await,
                _ => {
                    world
                        .core
                        .add_tag(item, name("rust"))
                        .await
                        .expect("tagged");
                    let tag = existing_tag(&world, "rust").await;
                    world.core.remove_tag(item, tag).await
                }
            }
            .expect("done")
            .expect("an entry");
            the_phone_did(&world, change).await;
            let before = world.snapshot().await;
            let undone = world.core.undo(entry).await.expect("undone");
            assert_eq!(undone.outcome, UndoOutcome::ChangedSince, "{kind}");
            assert_eq!(undone.item, Some(item), "{kind}");
            assert!(undone.place.is_some(), "{kind}");
            assert_eq!(before, world.snapshot().await, "{kind}: nothing changed");
            assert_eq!(
                rows_naming_tags(&world).await,
                Vec::<String>::new(),
                "{kind}: nothing is queued to undo it"
            );
        }
    }

    // --- the queue of what was never sent ---------------------------------------

    /// An article of Instapaper in a world that is offline, so that nothing
    /// leaves the queue, and a folder of Instapaper.
    async fn waiting() -> (World, ItemId, FolderId) {
        let world = World::connected().await;
        let item = world.article(Residence::Instapaper, 100).await;
        let folder = world.folder("Work", Residence::Instapaper).await;
        world
            .sql(move |c| {
                c.execute("UPDATE folders SET remote_id = 77 WHERE id = ?1", [folder])?;
                Ok(())
            })
            .await;
        (world, item, folder)
    }

    #[tokio::test]
    async fn the_undo_of_a_command_that_was_not_sent_leaves_no_row_of_the_opposite_in_the_queue() {
        let (world, item, _) = waiting().await;
        let before = world.snapshot().await;
        let moved = world
            .core
            .move_to(item, Destination::Archive)
            .await
            .expect("moved")
            .expect("an entry");
        assert_eq!(rows_naming_tags(&world).await, ["move"]);
        let undone = world.core.undo(moved).await.expect("undone");
        assert_eq!(undone.outcome, UndoOutcome::Reverted);
        assert_queue_restored(&before, &world.snapshot().await);
        assert_restored(&before, &world.snapshot().await);

        let liked = world
            .core
            .set_liked(item, true)
            .await
            .expect("liked")
            .expect("an entry");
        world.core.undo(liked).await.expect("undone");
        assert_queue_restored(&before, &world.snapshot().await);

        let tagged = world
            .core
            .add_tag(item, name("rust"))
            .await
            .expect("tagged")
            .expect("an entry");
        world.core.undo(tagged).await.expect("undone");
        assert_queue_restored(&before, &world.snapshot().await);
        assert_eq!(rows_naming_tags(&world).await, Vec::<String>::new());
    }

    #[tokio::test]
    async fn the_undo_of_a_command_that_took_the_place_of_a_row_brings_that_row_back() {
        let (world, item, folder) = waiting().await;
        world
            .core
            .move_to(item, Destination::Archive)
            .await
            .expect("moved");
        world.core.set_liked(item, true).await.expect("liked");
        world
            .core
            .add_tag(item, name("rust"))
            .await
            .expect("tagged");
        let tag = existing_tag(&world, "rust").await;
        let before = world.snapshot().await;

        let moved = world
            .core
            .move_to(item, Destination::Folder(folder))
            .await
            .expect("moved")
            .expect("an entry");
        let unliked = world
            .core
            .set_liked(item, false)
            .await
            .expect("unliked")
            .expect("an entry");
        let untagged = world
            .core
            .remove_tag(item, tag)
            .await
            .expect("untagged")
            .expect("an entry");
        for entry in [untagged, unliked, moved] {
            let undone = world.core.undo(entry).await.expect("undone");
            assert_eq!(undone.outcome, UndoOutcome::Reverted);
        }
        assert_queue_restored(&before, &world.snapshot().await);
        assert_restored(&before, &world.snapshot().await);
    }

    #[tokio::test]
    async fn the_undo_of_a_command_that_may_have_been_sent_queues_the_opposite() {
        let (world, item, _) = waiting().await;
        let moved = world
            .core
            .move_to(item, Destination::Archive)
            .await
            .expect("moved")
            .expect("an entry");
        // The request left, and its answer is not known.
        world
            .sql(|c| {
                c.execute("UPDATE outbox SET sent_at = 1", [])?;
                Ok(())
            })
            .await;
        let undone = world.core.undo(moved).await.expect("undone");
        assert_eq!(undone.outcome, UndoOutcome::Reverted);
        assert!(!article(&world, item).await.archived);
        assert_eq!(rows_naming_tags(&world).await, ["move"]);
        let sent = world
            .sql(|c| {
                Ok(c.query_row("SELECT sent_at FROM outbox", [], |row| {
                    row.get::<_, Option<i64>>(0)
                })?)
            })
            .await;
        assert_eq!(sent, None, "a row that says how the article is now");
    }

    #[tokio::test]
    async fn the_undo_of_a_command_that_was_answered_queues_the_opposite() {
        let (world, item, _) = waiting().await;
        let liked = world
            .core
            .set_liked(item, true)
            .await
            .expect("liked")
            .expect("an entry");
        // It went, was answered, and left the queue.
        the_phone_did(&world, "SELECT 1").await;
        let undone = world.core.undo(liked).await.expect("undone");
        assert_eq!(undone.outcome, UndoOutcome::Reverted);
        assert!(!article(&world, item).await.liked);
        assert_eq!(rows_naming_tags(&world).await, ["like"]);
    }

    #[tokio::test]
    async fn the_undo_of_a_row_that_was_tried_or_may_be_on_its_way_queues_the_opposite() {
        // A try that failed may have reached Instapaper, and a row that is
        // marked may be on its way, or was when its push was cut.
        for sending in [false, true] {
            let (world, item, _) = waiting().await;
            let moved = world
                .core
                .move_to(item, Destination::Archive)
                .await
                .expect("moved")
                .expect("an entry");
            if sending {
                world
                    .sql(|c| {
                        c.execute("UPDATE outbox SET sent_at = 1", [])?;
                        Ok(())
                    })
                    .await;
            } else {
                world
                    .sql(|c| {
                        c.execute("UPDATE outbox SET attempts = 1", [])?;
                        Ok(())
                    })
                    .await;
            }
            let undone = world.core.undo(moved).await.expect("undone");
            assert_eq!(undone.outcome, UndoOutcome::Reverted, "sending {sending}");
            assert!(!article(&world, item).await.archived);
            let rows = world
                .sql(|c| {
                    Ok(c.query_row(
                        "SELECT count(*), max(data ->> '$.to') FROM outbox",
                        [],
                        |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
                    )?)
                })
                .await;
            assert_eq!(rows, (1, "inbox".to_owned()), "sending {sending}");
        }
    }

    #[tokio::test]
    async fn the_undo_of_a_tag_that_a_row_on_its_way_may_have_made_keeps_the_tag() {
        let (world, item, _) = waiting().await;
        let tagged = world
            .core
            .add_tag(item, name("rust"))
            .await
            .expect("tagged")
            .expect("an entry");
        world
            .sql(|c| {
                c.execute("UPDATE outbox SET sent_at = 1", [])?;
                Ok(())
            })
            .await;
        world.core.undo(tagged).await.expect("undone");
        assert_eq!(tag_count(&world, "rust").await, 1);
        assert_eq!(rows_naming_tags(&world).await, ["remove_tag"]);
    }

    async fn since(world: &World) -> Option<i64> {
        world
            .sql(|c| {
                Ok(c.query_row("SELECT since FROM sync_state", [], |row| {
                    row.get::<_, Option<i64>>(0)
                })?)
            })
            .await
    }

    #[tokio::test]
    async fn an_undo_that_takes_a_row_out_after_a_pull_ended_asks_for_a_complete_pull() {
        let (world, item, _) = waiting().await;
        world
            .sql(|c| {
                c.execute("UPDATE sync_state SET since = 100", [])?;
                Ok(())
            })
            .await;
        // No pull since: it passed over nothing.
        let moved = world
            .core
            .move_to(item, Destination::Archive)
            .await
            .expect("moved")
            .expect("an entry");
        world.core.undo(moved).await.expect("undone");
        assert_eq!(since(&world).await, Some(100));

        let moved = world
            .core
            .move_to(item, Destination::Archive)
            .await
            .expect("moved")
            .expect("an entry");
        // A pull ended, and left the bookmark as it was here: the row waited.
        world
            .sql(|c| {
                c.execute("UPDATE sync_state SET since = 200", [])?;
                Ok(())
            })
            .await;
        world.core.undo(moved).await.expect("undone");
        assert_eq!(since(&world).await, None, "the next pull is a complete one");
    }

    #[tokio::test]
    async fn an_undo_that_queues_something_tells_how_many_changes_wait() {
        let world = World::connected().await;
        let one = world.article(Residence::Instapaper, 100).await;
        let two = world.article(Residence::Instapaper, 101).await;
        world.core.delete(one).await.expect("deleted");
        let deleted = world.core.delete(two).await.expect("deleted");
        let (told, held) = world.waiting_told().await;
        assert_eq!((told, held), (2, 2));
        world.core.undo(deleted).await.expect("undone");
        let (told, held) = world.waiting_told().await;
        assert_ne!(held, 2, "the undo left the queue as it was");
        assert_eq!(told, held, "the status does not say what waits");
    }

    #[tokio::test]
    async fn the_undo_of_a_command_of_the_lists_tells_what_it_changed() {
        let world = World::new().await;
        let one = world.folder("One", Residence::Local).await;
        let two = world.folder("Two", Residence::Local).await;
        let tag = tag_of(&world, "Rust").await;
        let deleted = world.core.delete_folder(two).await.expect("deleted");
        let renamed = world
            .core
            .rename_folder(one, name("Uno"))
            .await
            .expect("renamed");
        let tag_renamed = world
            .core
            .rename_tag(tag, name("Crabs"))
            .await
            .expect("renamed")
            .expect("an entry");
        let mut events = world.events().await;
        world.core.undo(tag_renamed).await.expect("undone");
        let seen = drained(&mut events).await;
        assert!(seen.contains(&Event::Tags), "{seen:?}");
        assert!(
            seen.contains(&Event::Articles(Articles::Unknown)),
            "{seen:?}"
        );
        world.core.undo(renamed).await.expect("undone");
        let seen = drained(&mut events).await;
        assert!(seen.contains(&Event::Folders), "{seen:?}");
        assert!(
            seen.contains(&Event::Articles(Articles::Unknown)),
            "{seen:?}"
        );
        world.core.undo(deleted).await.expect("undone");
        let seen = drained(&mut events).await;
        assert!(seen.contains(&Event::Folders), "{seen:?}");
        assert!(
            seen.contains(&Event::Articles(Articles::Unknown)),
            "{seen:?}"
        );
    }

    // --- the tag that add_tag made -------------------------------------------------

    async fn tag_count(world: &World, typed: &'static str) -> usize {
        world
            .sql(move |c| Ok(usize::from(tags::find_by_name(c, typed)?.is_some())))
            .await
    }

    async fn rows_naming_tags(world: &World) -> Vec<String> {
        world
            .sql(|c| {
                Ok(c.prepare("SELECT action FROM outbox ORDER BY id")?
                    .query_map([], |row| row.get::<_, String>(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()?)
            })
            .await
    }

    #[tokio::test]
    async fn the_undo_of_an_add_tag_that_made_the_tag_takes_the_tag_away_and_its_rows_of_the_queue()
    {
        for residence in [Residence::Local, Residence::Instapaper] {
            let world = World::connected().await;
            let item = world.article(residence, 100).await;
            let before = world.snapshot().await;
            let added = world
                .core
                .add_tag(item, name("rust"))
                .await
                .expect("tagged")
                .expect("an entry");
            assert_eq!(tag_count(&world, "rust").await, 1);
            let mut events = world.events().await;
            let undone = world.core.undo(added).await.expect("undone");
            assert_eq!(undone.outcome, UndoOutcome::Reverted, "{residence:?}");
            assert_eq!(tag_count(&world, "rust").await, 0, "{residence:?}");
            assert_eq!(
                rows_naming_tags(&world).await,
                Vec::<String>::new(),
                "{residence:?}"
            );
            assert_restored(&before, &world.snapshot().await);
            assert!(drained(&mut events).await.contains(&Event::Tags));
        }
    }

    #[tokio::test]
    async fn the_undo_of_an_add_tag_leaves_the_tag_that_another_article_has() {
        let world = World::new().await;
        let one = world.article(Residence::Local, 100).await;
        let two = world.article(Residence::Local, 101).await;
        let added = world
            .core
            .add_tag(one, name("rust"))
            .await
            .expect("tagged")
            .expect("an entry");
        world.core.add_tag(two, name("Rust")).await.expect("tagged");
        world.core.undo(added).await.expect("undone");
        assert_eq!(tag_names(&world, one).await, Vec::<String>::new());
        assert_eq!(tag_names(&world, two).await, ["rust"]);
    }

    #[tokio::test]
    async fn the_undo_of_an_add_tag_leaves_a_tag_that_instapaper_knows() {
        let world = World::connected().await;
        let item = world.article(Residence::Instapaper, 100).await;
        let added = world
            .core
            .add_tag(item, name("rust"))
            .await
            .expect("tagged")
            .expect("an entry");
        // A pull gave it the id that Instapaper has for it.
        world
            .sql(|c| {
                c.execute("UPDATE tags SET remote_id = 5 WHERE name = 'rust'", [])?;
                Ok(())
            })
            .await;
        world.core.undo(added).await.expect("undone");
        assert_eq!(tag_count(&world, "rust").await, 1);
        let queued = rows_naming_tags(&world).await;
        assert!(
            queued.iter().all(|action| action != "create_tag"),
            "{queued:?}"
        );
    }

    #[tokio::test]
    async fn the_undo_of_an_add_tag_leaves_a_tag_that_a_request_may_have_reached() {
        let world = World::connected().await;
        let item = world.article(Residence::Instapaper, 100).await;
        let added = world
            .core
            .add_tag(item, name("rust"))
            .await
            .expect("tagged")
            .expect("an entry");
        // The request left, and its answer is not known.
        world
            .sql(|c| {
                c.execute("UPDATE outbox SET sent_at = 1", [])?;
                Ok(())
            })
            .await;
        let undone = world.core.undo(added).await.expect("undone");
        assert_eq!(undone.outcome, UndoOutcome::Reverted);
        assert_eq!(tag_count(&world, "rust").await, 1);
        // What the queue says is still said of a tag that is there.
        let snapshot = world.snapshot().await;
        assert_eq!(snapshot.stale, Vec::<String>::new());
    }

    #[tokio::test]
    async fn the_undo_of_an_add_tag_whose_row_was_answered_leaves_the_tag() {
        let world = World::connected().await;
        let item = world.article(Residence::Instapaper, 100).await;
        let added = world
            .core
            .add_tag(item, name("rust"))
            .await
            .expect("tagged")
            .expect("an entry");
        // It went, was answered, and left the queue: Instapaper has the tag.
        the_phone_did(&world, "SELECT 1").await;
        let undone = world.core.undo(added).await.expect("undone");
        assert_eq!(undone.outcome, UndoOutcome::Reverted);
        assert_eq!(tag_count(&world, "rust").await, 1);
        assert_eq!(rows_naming_tags(&world).await, ["remove_tag"]);
    }

    #[tokio::test]
    async fn the_undo_of_an_add_tag_leaves_a_tag_whose_removal_from_another_article_was_tried() {
        let world = World::connected().await;
        let one = world.article(Residence::Instapaper, 100).await;
        let two = world.article(Residence::Instapaper, 101).await;
        let added = world
            .core
            .add_tag(one, name("rust"))
            .await
            .expect("tagged")
            .expect("an entry");
        world.core.add_tag(two, name("Rust")).await.expect("tagged");
        let tag = existing_tag(&world, "rust").await;
        world.core.remove_tag(two, tag).await.expect("removed");
        // The removal was tried: it failed, but it may have reached Instapaper,
        // which then knows the tag.
        world
            .sql(|c| {
                c.execute(
                    "UPDATE outbox SET attempts = 1 WHERE action = 'remove_tag'",
                    [],
                )?;
                Ok(())
            })
            .await;
        world.core.undo(added).await.expect("undone");
        assert_eq!(tag_count(&world, "rust").await, 1);
        let queued = rows_naming_tags(&world).await;
        assert!(
            queued.iter().any(|action| action == "remove_tag"),
            "{queued:?}"
        );
    }

    #[tokio::test]
    async fn the_undo_of_an_add_tag_leaves_a_tag_that_the_save_of_another_article_may_have_carried()
    {
        let world = World::connected().await;
        let one = world.article(Residence::Instapaper, 100).await;
        let Saved::New { item: two, .. } = world
            .core
            .save_url(
                Address::parse("https://example.org/two").expect("an address"),
                SaveTo::Synced,
            )
            .await
            .expect("saved")
        else {
            panic!("a new article");
        };
        let added = world
            .core
            .add_tag(one, name("rust"))
            .await
            .expect("tagged")
            .expect("an entry");
        world.core.add_tag(two, name("Rust")).await.expect("tagged");
        // The save of the second article left, and its answer is not known: it
        // carried the tag, and the removal that follows it is queued.
        world
            .sql(|c| {
                c.execute("UPDATE outbox SET sent_at = 1 WHERE action = 'save'", [])?;
                Ok(())
            })
            .await;
        let tag = existing_tag(&world, "rust").await;
        world.core.remove_tag(two, tag).await.expect("removed");
        let queued = rows_naming_tags(&world).await;
        assert!(
            queued.iter().any(|action| action == "remove_tag"),
            "{queued:?}"
        );
        world.core.undo(added).await.expect("undone");
        assert_eq!(tag_count(&world, "rust").await, 1);
        let queued = rows_naming_tags(&world).await;
        assert!(
            queued.iter().any(|action| action == "remove_tag"),
            "{queued:?}"
        );
    }

    #[tokio::test]
    async fn a_row_that_no_trace_follows_is_taken_for_one_that_left() {
        let world = World::new().await;
        let left = world
            .core
            .library()
            .expect("a library")
            .call(|connection| {
                let transaction = connection.transaction()?;
                trace_left(&transaction, None)
            })
            .await
            .expect("a call");
        assert!(left);
    }

    #[tokio::test]
    async fn the_undo_of_an_add_tag_of_a_tag_that_was_there_leaves_it() {
        let world = World::new().await;
        let item = world.article(Residence::Local, 100).await;
        tag_of(&world, "rust").await;
        let added = world
            .core
            .add_tag(item, name("RUST"))
            .await
            .expect("tagged")
            .expect("an entry");
        world.core.undo(added).await.expect("undone");
        assert_eq!(tag_count(&world, "rust").await, 1);
    }

    #[tokio::test]
    async fn a_rename_of_a_tag_is_undone_after_the_tag_that_took_its_old_name_is_gone() {
        let world = World::new().await;
        let item = world.article(Residence::Local, 100).await;
        let tag = tag_of(&world, "red").await;
        let renamed = world
            .core
            .rename_tag(tag, name("blue"))
            .await
            .expect("renamed")
            .expect("an entry");
        // "red" is free now, and `add_tag` makes another tag of that name.
        let added = world
            .core
            .add_tag(item, name("red"))
            .await
            .expect("tagged")
            .expect("an entry");
        world.core.undo(added).await.expect("undone");
        // It does not stay to take the name back from the one that had it.
        let undone = world.core.undo(renamed).await.expect("undone");
        assert_eq!(undone.outcome, UndoOutcome::Reverted);
        assert_eq!(tag_count(&world, "red").await, 1);
        assert_eq!(tag_count(&world, "blue").await, 0);
    }

    async fn made_tag_with_a_rename_waiting(world: &World) -> (UndoId, UndoId) {
        let item = world.article(Residence::Instapaper, 100).await;
        let added = world
            .core
            .add_tag(item, name("rust"))
            .await
            .expect("tagged")
            .expect("an entry");
        let tag = existing_tag(world, "rust").await;
        let renamed = world
            .core
            .rename_tag(tag, name("ruby"))
            .await
            .expect("renamed")
            .expect("an entry");
        // The rename waits in the queue, for a tag that Instapaper has not made.
        assert!(rows_naming_tags(world)
            .await
            .contains(&"rename_tag".to_owned()));
        (added, renamed)
    }

    #[tokio::test]
    async fn the_undo_of_an_add_tag_takes_with_the_tag_the_rename_that_waits_for_it() {
        let world = World::connected().await;
        let (added, renamed) = made_tag_with_a_rename_waiting(&world).await;
        world.core.undo(added).await.expect("undone");
        assert_eq!(tag_count(&world, "ruby").await, 0);
        assert_eq!(rows_naming_tags(&world).await, Vec::<String>::new());
        // The rename has nothing to rename any more.
        let undone = world.core.undo(renamed).await.expect("undone");
        assert_eq!(undone.outcome, UndoOutcome::Gone);
    }

    #[tokio::test]
    async fn the_undo_of_an_add_tag_leaves_a_tag_whose_rename_may_have_reached_instapaper() {
        let world = World::connected().await;
        let (added, _) = made_tag_with_a_rename_waiting(&world).await;
        world
            .sql(|c| {
                c.execute(
                    "UPDATE outbox SET sent_at = 1 WHERE action = 'rename_tag'",
                    [],
                )?;
                Ok(())
            })
            .await;
        world.core.undo(added).await.expect("undone");
        assert_eq!(tag_count(&world, "ruby").await, 1);
        assert_eq!(world.snapshot().await.stale, Vec::<String>::new());
    }

    /// A row that makes the tag, as a queue from before may hold.
    async fn queue_the_making_of(world: &World, sent: bool) {
        world
            .sql(move |c| {
                c.execute(
                    "INSERT INTO outbox (action, data, created_at, sent_at)
                     SELECT 'create_tag', json_object('tag', json_object('id', id, 'name', name)),
                            0, CASE WHEN ?1 THEN 1 END
                     FROM tags WHERE name = 'rust'",
                    [sent],
                )?;
                Ok(())
            })
            .await;
    }

    #[tokio::test]
    async fn the_undo_of_an_add_tag_takes_with_the_tag_the_row_that_makes_it() {
        let world = World::connected().await;
        let item = world.article(Residence::Local, 100).await;
        let added = world
            .core
            .add_tag(item, name("rust"))
            .await
            .expect("tagged")
            .expect("an entry");
        queue_the_making_of(&world, false).await;
        world.core.undo(added).await.expect("undone");
        assert_eq!(tag_count(&world, "rust").await, 0);
        assert_eq!(rows_naming_tags(&world).await, Vec::<String>::new());
    }

    #[tokio::test]
    async fn the_undo_of_an_add_tag_leaves_a_tag_whose_making_may_have_reached_instapaper() {
        let world = World::connected().await;
        let item = world.article(Residence::Local, 100).await;
        let added = world
            .core
            .add_tag(item, name("rust"))
            .await
            .expect("tagged")
            .expect("an entry");
        queue_the_making_of(&world, true).await;
        world.core.undo(added).await.expect("undone");
        assert_eq!(tag_count(&world, "rust").await, 1);
        assert_eq!(world.snapshot().await.stale, Vec::<String>::new());
    }
}
