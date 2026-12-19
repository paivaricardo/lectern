// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The rows of the `outbox` table: adding one, joining those on the same
//! thing, and finding and changing them.

use jiff::Timestamp;
use rusqlite::{params, Connection, OptionalExtension, Row as SqlRow, Transaction};

use super::{Action, QueuedTag};
use crate::instapaper::types::BookmarkId;
use crate::library::types::{Item, ItemId, TagId};
use crate::library::LibraryError;

/// The id of a row, which is also its place in the queue.
pub(super) type RowId = i64;

/// The columns of a row, in the order [`Stored::read`] reads them: all but
/// the attachment, which may have 5 MB.
const COLUMNS: &str = "id, item_id, remote_id, action, data, created_at, attempts, not_before,
    sent_at";

/// A row as the table has it.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Stored {
    pub id: RowId,
    pub item_id: Option<ItemId>,
    pub remote_id: Option<BookmarkId>,
    /// `None` when it cannot be read: the row is damaged, or of another version
    /// of Lectern. The next push takes it out, and until then it is about
    /// nothing.
    pub action: Option<Action>,
    name: String,
    data: String,
    pub created_at: i64,
    pub attempts: u32,
    pub not_before: Option<i64>,
    pub sent_at: Option<i64>,
}

impl Stored {
    fn read(row: &SqlRow<'_>) -> rusqlite::Result<Self> {
        let (name, data): (String, String) = (row.get(3)?, row.get(4)?);
        Ok(Self {
            id: row.get(0)?,
            item_id: row.get(1)?,
            remote_id: row.get(2)?,
            action: Action::decode(&name, &data).ok(),
            name,
            data,
            created_at: row.get(5)?,
            attempts: row.get(6)?,
            not_before: row.get(7)?,
            sent_at: row.get(8)?,
        })
    }

    /// The name of its action, as the table has it.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Whether it is the save or the upload of its item.
    pub fn creates_bookmark(&self) -> bool {
        matches!(self.name.as_str(), "save" | "upload")
    }
}

/// Adds a row at the end of the queue.
pub(super) fn add(
    connection: &Connection,
    action: &Action,
    item: Option<(ItemId, Option<BookmarkId>)>,
    now: Timestamp,
    not_before: Option<Timestamp>,
) -> Result<RowId, LibraryError> {
    let (name, data) = action.encode()?;
    connection
        .prepare_cached(
            "INSERT INTO outbox (item_id, remote_id, action, data, created_at, not_before)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )?
        .execute(params![
            item.map(|(id, _)| id),
            item.and_then(|(_, bookmark)| bookmark),
            name,
            data,
            now.as_second(),
            not_before.map(Timestamp::as_second),
        ])?;
    Ok(connection.last_insert_rowid())
}

/// Queues an action on an item that lives on Instapaper, in place of the
/// older one on the same thing.
///
/// While the save of the item was never sent, an action that only takes back
/// another one adds no row: Instapaper never heard of what it undoes.
pub(super) fn add_on_item(
    connection: &Connection,
    item: &Item,
    action: &Action,
    now: Timestamp,
) -> Result<(), LibraryError> {
    remove_same(connection, item.id, action, RowId::MAX)?;
    let takes_back = matches!(
        action,
        Action::Move {
            to: super::Destination::ToRead,
            ..
        } | Action::Like { liked: false, .. }
            | Action::RemoveTag { .. }
    );
    if takes_back && save_of(connection, item.id)?.is_some_and(|save| save.sent_at.is_none()) {
        return Ok(());
    }
    add(
        connection,
        action,
        Some((item.id, item.remote_id)),
        now,
        None,
    )?;
    Ok(())
}

/// Removes the rows of the item before `before` that are on the same thing as
/// `action`: the place, the like, the progress, or the same tag.
pub(super) fn remove_same(
    connection: &Connection,
    item: ItemId,
    action: &Action,
    before: RowId,
) -> Result<(), LibraryError> {
    let (names, tag) = match action {
        Action::Move { .. } => ("'move'", None),
        Action::Like { .. } => ("'like'", None),
        Action::Progress { .. } => ("'progress'", None),
        Action::AddTag { tag, .. } | Action::RemoveTag { tag, .. } => {
            ("'add_tag', 'remove_tag'", Some(tag.id))
        }
        _ => return Ok(()),
    };
    connection
        .prepare_cached(&format!(
            "DELETE FROM outbox WHERE item_id = ?1 AND id < ?2 AND action IN ({names})
             AND (?3 IS NULL OR data ->> '$.tag.id' = ?3)"
        ))?
        .execute(params![item, before, tag])?;
    Ok(())
}

/// Joins again the rows of an item that got those of another one: of two on
/// the same thing, the later one stays.
pub(super) fn join_again(connection: &Connection, item: ItemId) -> Result<(), LibraryError> {
    for row in of_item(connection, item)? {
        if let Some(action) = &row.action {
            remove_same(connection, item, action, row.id)?;
        }
    }
    Ok(())
}

/// The first row after `after` that may go now. A time too far ahead is of a
/// clock that was put back since, and does not count.
pub(super) fn first_due(
    connection: &Connection,
    after: RowId,
    now: Timestamp,
    longest_wait: i64,
) -> Result<Option<Stored>, LibraryError> {
    Ok(connection
        .prepare_cached(&format!(
            "SELECT {COLUMNS} FROM outbox
             WHERE id > ?1 AND (not_before IS NULL OR not_before <= ?2 OR not_before > ?2 + ?3)
             ORDER BY id LIMIT 1"
        ))?
        .query_row(params![after, now.as_second(), longest_wait], Stored::read)
        .optional()?)
}

pub(super) fn get(connection: &Connection, id: RowId) -> Result<Option<Stored>, LibraryError> {
    Ok(connection
        .prepare_cached(&format!("SELECT {COLUMNS} FROM outbox WHERE id = ?1"))?
        .query_row([id], Stored::read)
        .optional()?)
}

/// The rows of an item that is in the library, in order.
pub(super) fn of_item(connection: &Connection, item: ItemId) -> Result<Vec<Stored>, LibraryError> {
    select(connection, "item_id = ?1", item)
}

/// The rows of an item that is gone and whose bookmark nobody knows yet, in
/// order: they have only its local id.
pub(super) fn of_gone(connection: &Connection, item: ItemId) -> Result<Vec<Stored>, LibraryError> {
    let filter = "item_id IS NULL AND remote_id IS NULL AND data ->> '$.item' = ?1";
    select(connection, filter, item)
}

/// The rows whose action is `name`, in order.
pub(super) fn named(connection: &Connection, name: &str) -> Result<Vec<Stored>, LibraryError> {
    select(connection, "action = ?1", name)
}

fn select(
    connection: &Connection,
    filter: &str,
    value: impl rusqlite::ToSql,
) -> Result<Vec<Stored>, LibraryError> {
    let mut statement = connection.prepare_cached(&format!(
        "SELECT {COLUMNS} FROM outbox WHERE {filter} ORDER BY id"
    ))?;
    let rows = statement.query_map([value], Stored::read)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// The save or the upload that an item waits for, if any: of one that is in
/// the library, or of one that is gone.
pub(super) fn save_of(
    connection: &Connection,
    item: ItemId,
) -> Result<Option<Stored>, LibraryError> {
    let mut rows = of_item(connection, item)?;
    if rows.is_empty() {
        rows = of_gone(connection, item)?;
    }
    Ok(rows.into_iter().find(Stored::creates_bookmark))
}

/// Whether some row in the queue is on the tag `tag`.
pub(super) fn has_tag(connection: &Connection, tag: TagId) -> Result<bool, LibraryError> {
    Ok(connection
        .prepare_cached("SELECT 1 FROM outbox WHERE data ->> '$.tag.id' = ?1 LIMIT 1")?
        .exists([tag])?)
}

pub(super) fn remove(connection: &Connection, id: RowId) -> Result<bool, LibraryError> {
    let removed = connection
        .prepare_cached("DELETE FROM outbox WHERE id = ?1")?
        .execute([id])?;
    Ok(removed > 0)
}

/// Writes the action of a row again, with what was learned since.
pub(super) fn rewrite(
    connection: &Connection,
    id: RowId,
    action: &Action,
) -> Result<(), LibraryError> {
    let (name, data) = action.encode()?;
    connection
        .prepare_cached("UPDATE outbox SET action = ?2, data = ?3 WHERE id = ?1")?
        .execute(params![id, name, data])?;
    Ok(())
}

/// Says when a request for the row left whose answer is not known.
pub(super) fn set_sent(
    connection: &Connection,
    id: RowId,
    sent_at: Option<i64>,
) -> Result<(), LibraryError> {
    connection
        .prepare_cached("UPDATE outbox SET sent_at = ?2 WHERE id = ?1")?
        .execute(params![id, sent_at])?;
    Ok(())
}

/// Puts the row off until `not_before`, after this many attempts.
pub(super) fn put_off(
    connection: &Connection,
    id: RowId,
    attempts: u32,
    not_before: i64,
) -> Result<(), LibraryError> {
    connection
        .prepare_cached("UPDATE outbox SET attempts = ?2, not_before = ?3 WHERE id = ?1")?
        .execute(params![id, attempts, not_before])?;
    Ok(())
}

/// Puts off to `until` every row that would go before.
pub(super) fn postpone_all(connection: &Connection, until: i64) -> Result<(), LibraryError> {
    connection
        .prepare_cached(
            "UPDATE outbox SET not_before = ?1 WHERE not_before IS NULL OR not_before < ?1",
        )?
        .execute([until])?;
    Ok(())
}

/// Gives the rows of an item the id of its bookmark.
pub(super) fn set_bookmark(
    connection: &Connection,
    item: ItemId,
    bookmark: BookmarkId,
) -> Result<(), LibraryError> {
    connection.execute(
        "UPDATE outbox SET remote_id = ?2
         WHERE remote_id IS NULL AND (item_id = ?1 OR (item_id IS NULL AND data ->> '$.item' = ?1))",
        params![item, bookmark],
    )?;
    Ok(())
}

/// Gives the rows of `from`, which became one with `into`, the local id of
/// that one: `items::merge` changes the column alone.
pub(super) fn relabel(
    connection: &Connection,
    from: ItemId,
    into: ItemId,
) -> Result<(), LibraryError> {
    connection.execute(
        "UPDATE outbox SET data = json_set(data, '$.item', ?2) WHERE data ->> '$.item' = ?1",
        params![from, into],
    )?;
    Ok(())
}

/// Gives a row its item again, which is back in the library.
pub(super) fn set_item(
    connection: &Connection,
    id: RowId,
    item: ItemId,
) -> Result<(), LibraryError> {
    connection.execute(
        "UPDATE outbox SET item_id = ?2 WHERE id = ?1",
        params![id, item],
    )?;
    Ok(())
}

/// The file of an upload.
pub(super) fn attachment(
    connection: &Connection,
    id: RowId,
) -> Result<Option<Vec<u8>>, LibraryError> {
    Ok(connection
        .prepare_cached("SELECT attachment FROM outbox WHERE id = ?1")?
        .query_row([id], |row| row.get(0))
        .optional()?
        .flatten())
}

pub(super) fn attach(
    connection: &Connection,
    id: RowId,
    bytes: Option<&[u8]>,
) -> Result<(), LibraryError> {
    connection.execute(
        "UPDATE outbox SET attachment = ?2 WHERE id = ?1",
        params![id, bytes],
    )?;
    Ok(())
}

/// Puts back a row that left, with its id and so in its place.
pub(super) fn put_back(
    transaction: &Transaction<'_>,
    row: &Stored,
    item: Option<ItemId>,
    bookmark: Option<BookmarkId>,
    attachment: Option<&[u8]>,
) -> Result<(), LibraryError> {
    transaction.execute(
        "INSERT INTO outbox (id, item_id, remote_id, action, data, attachment, created_at,
                             attempts, not_before, sent_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            row.id,
            item,
            bookmark,
            row.name,
            row.data,
            attachment,
            row.created_at,
            row.attempts,
            row.not_before,
            row.sent_at,
        ],
    )?;
    Ok(())
}

/// The last id the queue ever gave. With the same one later, nothing was
/// queued in between.
pub(super) fn last_given(connection: &Connection) -> Result<RowId, LibraryError> {
    Ok(connection
        .query_row(
            "SELECT seq FROM sqlite_sequence WHERE name = 'outbox'",
            [],
            |row| row.get(0),
        )
        .optional()?
        .unwrap_or(0))
}

/// A tag as an action keeps it.
pub(super) fn queued(tag: &crate::library::types::Tag) -> QueuedTag {
    QueuedTag {
        id: tag.id,
        name: tag.name.clone(),
        remote_id: tag.remote_id,
    }
}
