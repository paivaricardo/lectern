// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What a command on one thing of an article leaves in the queue, and taking it
//! back.
//!
//! A command on the place, the like or a tag of an article that lives on
//! Instapaper puts a row in the queue, in place of the older one on the same
//! thing. If the person undoes it, what the queue should end holding is what it
//! held before the command, and not a row that asks for the opposite:
//!
//! - The row never left (it has no `attempts`: a Move, a like or a tag has no
//!   mark of what was sent, so a try that failed is the sign that it may have
//!   reached Instapaper): it goes, and the rows it took the place of are back.
//!   Nothing is asked of Instapaper, so the change that another device made
//!   meanwhile is not undone by a row that says "as it was". If a pull ended in
//!   between, it passed over the bookmark, whose place, like or tags it left as
//!   they were here because the row was waiting: the next pull is a complete
//!   one, as for [`undo_delete`](super::undo_delete).
//! - The row left, or may have, or is gone because it was answered: the
//!   caller queues the opposite, as it always did. So when the save of the
//!   article left and has no answer yet: it carries the place and the tags of
//!   the rows that follow it, and the row that waits may be in it.
//!
//! The command is told apart from the others by a [`Trace`], made around it:
//! [`trace`] before, [`traced`] after, in the same transaction.

use super::queue::{self, RowId};
use super::undo::{Kept, Moment};
use super::Action;
use crate::library::items;
use crate::library::types::{ItemId, TagId};
use crate::library::LibraryError;
use crate::sync::account;
use rusqlite::Transaction;

/// What a command changes, of which the queue holds one row at most.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Thing {
    /// The place: the Archive, a folder or To Read.
    Place,
    /// The like.
    Like,
    /// One tag, on or off.
    Tag(TagId),
}

impl Thing {
    fn holds(self, action: &Action) -> bool {
        match (self, action) {
            (Self::Place, Action::Move { .. }) | (Self::Like, Action::Like { .. }) => true,
            (
                Self::Tag(tag),
                Action::AddTag { tag: queued, .. } | Action::RemoveTag { tag: queued, .. },
            ) => queued.id == tag,
            _ => false,
        }
    }
}

/// What the queue held on a thing of an article around a command, to take the
/// command's row back ([`untrace`]). In memory only, as the undo is.
#[derive(Debug, Clone, PartialEq)]
pub struct Trace {
    item: ItemId,
    at: Moment,
    thing: Thing,
    /// Whether the article had its bookmark when the command was made: a save
    /// that answers after that carried no row of the command.
    bookmark_known: bool,
    /// The rows that the command's took the place of.
    replaced: Vec<Kept>,
    /// The row that the command queued, if it queued one.
    row: Option<RowId>,
}

/// The rows of `item` on `thing`, in order.
fn rows_on(
    transaction: &Transaction<'_>,
    item: ItemId,
    thing: Thing,
) -> Result<Vec<queue::Stored>, LibraryError> {
    Ok(queue::of_item(transaction, item)?
        .into_iter()
        .filter(|row| {
            row.action
                .as_ref()
                .is_some_and(|action| thing.holds(action))
        })
        .collect())
}

/// Whether the save of the article left and has no answer: it may have carried
/// the place and the tags of the rows that follow it.
pub fn save_may_carry(transaction: &Transaction<'_>, item: ItemId) -> Result<bool, LibraryError> {
    Ok(queue::save_of(transaction, item)?.is_some_and(|save| save.sent_at.is_some()))
}

/// Looks at the queue before a command on `thing` of `item`.
pub fn trace(
    transaction: &Transaction<'_>,
    item: ItemId,
    thing: Thing,
) -> Result<Trace, LibraryError> {
    let replaced = rows_on(transaction, item, thing)?
        .into_iter()
        .map(|row| Kept::of(transaction, row))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Trace {
        item,
        at: Moment::now(transaction)?,
        thing,
        bookmark_known: items::get(transaction, item)?.remote_id.is_some(),
        replaced,
        row: None,
    })
}

/// Looks at the queue after the command: the row that it queued, if any.
pub fn traced(transaction: &Transaction<'_>, trace: Trace) -> Result<Trace, LibraryError> {
    let row = rows_on(transaction, trace.item, trace.thing)?
        .last()
        .map(|row| row.id);
    Ok(Trace { row, ..trace })
}

/// Whether the row that the command queued left, or may have: it was tried, or
/// marked as sent, or answered (it is gone), or a save that left may have
/// carried it (one that has no answer yet, or that was answered since the
/// command, which was made before the article had its bookmark). Nothing is
/// asked of what the command did not queue: `false`.
pub fn left(transaction: &Transaction<'_>, trace: &Trace) -> Result<bool, LibraryError> {
    let Some(id) = trace.row else {
        return Ok(false);
    };
    let Some(row) = queue::get(transaction, id)? else {
        return Ok(true);
    };
    let carried = save_may_carry(transaction, trace.item)?
        || (!trace.bookmark_known && items::get(transaction, trace.item)?.remote_id.is_some());
    Ok(row.attempts > 0 || row.sent_at.is_some() || carried)
}

/// Takes back what the command queued, if Instapaper never heard of it.
///
/// `true`: the row is gone, and the rows it took the place of are back; the
/// caller sets the value of the article back, and queues nothing. `false`: the
/// row [`left`]; the caller queues what asks for the opposite.
pub fn untrace(transaction: &Transaction<'_>, trace: &Trace) -> Result<bool, LibraryError> {
    if let Some(id) = trace.row {
        if left(transaction, trace)? {
            return Ok(false);
        }
        queue::remove(transaction, id)?;
    }
    let item = items::get(transaction, trace.item)?;
    for Kept { row, attachment } in &trace.replaced {
        if queue::get(transaction, row.id)?.is_none() {
            let bookmark = row.remote_id.or(item.remote_id);
            let attachment = attachment.as_deref();
            queue::put_back(transaction, row, Some(item.id), bookmark, attachment)?;
        }
    }
    if trace.row.is_some() && Moment::now(transaction)?.since != trace.at.since {
        account::request_complete_pull(transaction)?;
    }
    Ok(true)
}
