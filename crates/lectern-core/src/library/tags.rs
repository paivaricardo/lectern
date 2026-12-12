// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The tags of Para ler: create, rename, list with their counts, find by the
//! start of the name, put on and take off an item, and follow those of an
//! Instapaper account. Written by TAR-051.
//!
//! Each function takes the connection that a closure of
//! [`Library::call`](super::connection::Library::call) has, so that a caller
//! can put several writes in one transaction. One that writes with several
//! statements takes a [`Transaction`], and none opens one: the caller does,
//! and on an error drops it without a commit.
//!
//! A name is stored without the white space around it, and is unique without
//! the case of ASCII letters, as the schema compares it: "rust" is "Rust".
//!
//! The pull reads the whole list of tags of the account, then the bookmarks:
//!
//! ```
//! use lectern_core::instapaper::types as remote;
//! use lectern_core::library::connection::Library;
//! use lectern_core::library::types::ItemId;
//! use lectern_core::library::{tags, LibraryError};
//!
//! async fn pull(
//!     library: &Library,
//!     account: Vec<remote::Tag>,
//!     item: ItemId,
//!     bookmark: remote::Bookmark,
//! ) -> Result<(), LibraryError> {
//!     library
//!         .call(move |connection| {
//!             let transaction = connection.transaction()?;
//!             let mirrored = tags::mirror_account(&transaction, &account)?;
//!             if mirrored.needs_complete_pull() {
//!                 // This pull, or the next one if this is cut short, asks
//!                 // for every bookmark.
//!                 transaction.execute(
//!                     "UPDATE sync_state SET since = NULL WHERE service = 'instapaper'",
//!                     [],
//!                 )?;
//!             }
//!             for stale in &mirrored.stale {
//!                 // ...but for an item with a tag action in the outbox.
//!                 tags::remove_from_item(&transaction, stale.item, stale.tag)?;
//!             }
//!             // The tags deleted on Instapaper go, but for those in use here.
//!             mirrored.delete_unused(&transaction)?;
//!             // Each bookmark, but for the same items.
//!             let tags = tags::mirror_bookmark(&transaction, &bookmark.tags)?;
//!             tags::set_for_item(&transaction, item, &tags)?;
//!             Ok(transaction.commit()?)
//!         })
//!         .await
//! }
//! ```

use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap, HashSet};

use rusqlite::{params, Connection, OptionalExtension, Row, Transaction};
use serde_json::Value;

use super::types::{ItemId, Tag, TagId};
use super::LibraryError;
use crate::instapaper::types as remote;

/// A tag, and how many items have it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagCount {
    pub tag: Tag,
    /// Every item with the tag, archived or not: as many as the list of the
    /// tag shows.
    pub items: u32,
}

/// The columns of a tag, in the order [`from_row`] reads them.
const COLUMNS: &str = "tags.id, tags.remote_id, tags.name";

/// The tag in a row of [`COLUMNS`].
fn from_row(row: &Row<'_>) -> rusqlite::Result<Tag> {
    Ok(Tag {
        id: row.get(0)?,
        remote_id: row.get(1)?,
        name: row.get(2)?,
    })
}

/// Creates a tag only in Lectern.
///
/// [`LibraryError::Duplicate`] when a tag has the name. The caller never
/// sends an empty name: the schema refuses it, as a
/// [`LibraryError::Statement`].
pub fn create(connection: &Connection, name: &str) -> Result<TagId, LibraryError> {
    // Not `RETURNING` with `query_row`, which stops at the first row: outside a
    // transaction, SQLite commits after it, and rusqlite drops the error of a
    // commit that failed. `execute` runs to the end, and answers with it.
    let created = connection
        .prepare_cached("INSERT INTO tags (name) VALUES (?1) ON CONFLICT (name) DO NOTHING")?
        .execute([name.trim()])?;
    if created == 0 {
        return Err(LibraryError::Duplicate);
    }
    Ok(TagId(connection.last_insert_rowid()))
}

/// Renames the tag `id`, and says whether its name changed.
///
/// [`LibraryError::Duplicate`] when another tag has the name; an empty one
/// is refused as in [`create`].
pub fn rename(connection: &Connection, id: TagId, name: &str) -> Result<bool, LibraryError> {
    let name = name.trim();
    // The trigger on the name indexes every item of the tag again, even when
    // the name is the same.
    if get(connection, id)?.name == name {
        return Ok(false);
    }
    set_name(connection, id, name)?;
    Ok(true)
}

/// Writes the name of the tag `id`. The name is the only unique column it
/// writes, so a [`LibraryError::Duplicate`] is about it.
fn set_name(connection: &Connection, id: TagId, name: &str) -> Result<(), LibraryError> {
    connection
        .prepare_cached("UPDATE tags SET name = ?2 WHERE id = ?1")?
        .execute(params![id, name])?;
    Ok(())
}

/// The tag `id`; [`LibraryError::NotFound`] when there is none.
pub fn get(connection: &Connection, id: TagId) -> Result<Tag, LibraryError> {
    Ok(connection
        .prepare_cached(&format!("SELECT {COLUMNS} FROM tags WHERE id = ?1"))?
        .query_row([id], from_row)?)
}

/// The tag with this name, if there is one, to pick it instead of creating
/// it.
pub fn find_by_name(connection: &Connection, name: &str) -> Result<Option<Tag>, LibraryError> {
    Ok(connection
        .prepare_cached(&format!("SELECT {COLUMNS} FROM tags WHERE name = ?1"))?
        .query_row([name.trim()], from_row)
        .optional()?)
}

/// Every tag, even with no item: the most used first, then by name.
pub fn list(connection: &Connection) -> Result<Vec<TagCount>, LibraryError> {
    let mut statement = connection.prepare_cached(&format!(
        "SELECT {COLUMNS}, (SELECT count(*) FROM item_tags WHERE tag_id = tags.id) AS items
         FROM tags ORDER BY items DESC, name"
    ))?;
    let tags = statement.query_map([], |row| {
        Ok(TagCount {
            tag: from_row(row)?,
            items: row.get(3)?,
        })
    })?;
    Ok(tags.collect::<rusqlite::Result<_>>()?)
}

/// The tags whose names start with `prefix`, at most `limit` of them, in the
/// order of [`list`]; with an empty prefix, the most used.
///
/// The case is ignored in every alphabet, not only in ASCII: "ág" finds
/// "Água", so whoever types "água" sees the tag there is before making a
/// second one.
pub fn complete(
    connection: &Connection,
    prefix: &str,
    limit: usize,
) -> Result<Vec<TagCount>, LibraryError> {
    let prefix = prefix.trim_start();
    let mut tags = list(connection)?;
    tags.retain(|count| starts_with(&count.tag.name, prefix));
    tags.truncate(limit);
    Ok(tags)
}

/// Whether `name` starts with `prefix`, without the case of any letter.
fn starts_with(name: &str, prefix: &str) -> bool {
    let mut letters = name.chars().flat_map(char::to_lowercase);
    prefix
        .chars()
        .flat_map(char::to_lowercase)
        .all(|letter| letters.next() == Some(letter))
}

/// The tags of an item, by name.
pub fn of_item(connection: &Connection, item: ItemId) -> Result<Vec<Tag>, LibraryError> {
    let mut statement = connection.prepare_cached(&format!(
        "SELECT {COLUMNS} FROM item_tags JOIN tags ON tags.id = item_tags.tag_id
         WHERE item_tags.item_id = ?1 ORDER BY tags.name"
    ))?;
    let tags = statement.query_map([item], from_row)?;
    Ok(tags.collect::<rusqlite::Result<_>>()?)
}

/// Puts a tag on an item, and says whether the item did not have it.
///
/// [`LibraryError::NotFound`] when there is no such item or tag.
pub fn add_to_item(
    connection: &Connection,
    item: ItemId,
    tag: TagId,
) -> Result<bool, LibraryError> {
    let added = connection
        .prepare_cached(
            "INSERT INTO item_tags (item_id, tag_id) VALUES (?1, ?2)
             ON CONFLICT (item_id, tag_id) DO NOTHING",
        )?
        .execute(params![item, tag])?;
    Ok(added > 0)
}

/// Takes a tag off an item, and says whether the item had it.
pub fn remove_from_item(
    connection: &Connection,
    item: ItemId,
    tag: TagId,
) -> Result<bool, LibraryError> {
    let removed = connection
        .prepare_cached("DELETE FROM item_tags WHERE item_id = ?1 AND tag_id = ?2")?
        .execute(params![item, tag])?;
    Ok(removed > 0)
}

/// Leaves an item with these tags and no other, and says whether anything
/// changed. A tag repeated in the list counts once.
///
/// Only the difference is written: each tag put on or taken off makes the
/// triggers index the whole text of the item again, so the tags that stay are
/// not touched.
///
/// With the tags that Instapaper answers for a bookmark, the caller first
/// looks in the outbox: while the item has another tag action there, it does
/// not call this, or the tag of that action would leave the item until its own
/// push. An action waits there also while the account is disconnected or the
/// sync is off. One that Instapaper refuses for good leaves the outbox and
/// clears `sync_state.since`, so that a complete pull gives the item the tags
/// of the server.
///
/// [`LibraryError::NotFound`], with nothing changed, when there is no such
/// item or one of the tags is not in the library.
pub fn set_for_item(
    transaction: &Transaction<'_>,
    item: ItemId,
    tags: &[TagId],
) -> Result<bool, LibraryError> {
    // An empty list would put nothing on an item that does not exist, and
    // answer that all went well.
    transaction
        .prepare_cached("SELECT 1 FROM items WHERE id = ?1")?
        .query_row([item], |_| Ok(()))?;
    let tags = Value::from_iter(tags.iter().map(|tag| tag.0)).to_string();
    // First the one that can be refused, for an unknown tag. The `WHERE true`
    // tells SQLite's parser that `ON` does not begin a join.
    let added = transaction
        .prepare_cached(
            "INSERT INTO item_tags (item_id, tag_id) SELECT ?1, value FROM json_each(?2) WHERE true
             ON CONFLICT (item_id, tag_id) DO NOTHING",
        )?
        .execute(params![item, tags])?;
    let removed = transaction
        .prepare_cached(
            "DELETE FROM item_tags
             WHERE item_id = ?1 AND tag_id NOT IN (SELECT value FROM json_each(?2))",
        )?
        .execute(params![item, tags])?;
    Ok(added + removed > 0)
}

/// Records Instapaper's id of a tag created in Lectern, once the server has
/// answered with it. The id it has, again, writes nothing.
///
/// A tag does not say which account it is of, so this cannot refuse an answer
/// that arrives after a change of account. The caller records an answer only
/// if the row of its action is still in the outbox, and looks for it in the
/// same transaction.
///
/// [`LibraryError::Duplicate`] when another tag has the id, and
/// [`LibraryError::Statement`] when this one has another id: a bug of the
/// caller, as a remote tag keeps its id.
pub fn set_remote_id(
    connection: &Connection,
    id: TagId,
    remote_id: remote::TagId,
) -> Result<(), LibraryError> {
    match get(connection, id)?.remote_id {
        Some(own) if own == remote_id => Ok(()),
        Some(_) => {
            tracing::warn!("a tag on Instapaper was given another remote id");
            Err(LibraryError::Statement)
        }
        None => {
            connection
                .prepare_cached("UPDATE tags SET remote_id = ?2 WHERE id = ?1")?
                .execute(params![id, remote_id])?;
            Ok(())
        }
    }
}

/// The local tags of a bookmark's tags, for [`set_for_item`]: those of a page
/// of the pull, or of the answer to a save.
///
/// A tag is found by its remote id, then by its name; one only in Lectern
/// with that name takes the remote id and keeps its items. The others are
/// created. The ids may repeat: two tags whose names differ only by case are
/// one here.
///
/// It never renames a tag, nor takes a remote id from the tag that has one:
/// a bookmark does not tell whether that tag was renamed or deleted. The
/// next [`mirror_account`] does.
pub fn mirror_bookmark(
    transaction: &Transaction<'_>,
    tags: &[remote::Tag],
) -> Result<Vec<TagId>, LibraryError> {
    let mut ids = Vec::with_capacity(tags.len());
    for tag in tags {
        let known = transaction
            .prepare_cached("SELECT id FROM tags WHERE remote_id = ?1")?
            .query_row([tag.id], |row| row.get(0))
            .optional()?;
        let name = tag.name.trim();
        if let Some(id) = known {
            ids.push(id);
        } else if !name.is_empty() {
            ids.push(adopt(transaction, tag.id, name)?.id);
        }
    }
    Ok(ids)
}

/// The tag with this name, created when there is none. It takes the remote
/// id, which no tag has, unless it has one already. Its name stays as it is.
///
/// It looks before it writes: an upsert that finds the tag there uses up an
/// id all the same, in every cycle of the pull.
fn adopt(
    transaction: &Transaction<'_>,
    remote_id: remote::TagId,
    name: &str,
) -> Result<Tag, LibraryError> {
    let id = match find_by_name(transaction, name)? {
        Some(tag) if tag.remote_id.is_some() => return Ok(tag),
        Some(tag) => {
            set_remote_id(transaction, tag.id, remote_id)?;
            tag.id
        }
        None => {
            transaction
                .prepare_cached("INSERT INTO tags (remote_id, name) VALUES (?1, ?2)")?
                .execute(params![remote_id, name])?;
            TagId(transaction.last_insert_rowid())
        }
    };
    get(transaction, id)
}

/// A tag on an item that came from Instapaper and is not there any more: see
/// [`Mirrored`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct StaleTag {
    pub item: ItemId,
    pub tag: TagId,
}

/// What [`mirror_account`] leaves to its caller, in the same transaction,
/// since it is told only once: whether the pull must be complete
/// ([`Self::needs_complete_pull`]), the stale tags, and then
/// [`Self::delete_unused`].
#[derive(Debug, PartialEq, Eq)]
#[must_use = "the stale tags are told only once"]
pub struct Mirrored {
    /// The tags that came from a remote tag that left the account, deleted
    /// there by another app, on items that have a bookmark. The server has
    /// them there no more, and no bookmark of a sync says so. The caller takes
    /// them off, with [`remove_from_item`], sparing the items whose tags have
    /// an action in the outbox.
    pub stale: Vec<StaleTag>,
    /// The tags that left the account. Private, so that no other tag can be
    /// handed to [`Self::delete_unused`].
    left: Vec<TagId>,
    /// Known from the start: the caller may empty `stale` before it asks.
    needs_complete_pull: bool,
}

impl Mirrored {
    /// Whether the pull must bring every bookmark, and not only those that
    /// changed. Then the caller clears `sync_state.since`, in the same
    /// transaction, so that a pull cut short is still complete the next time.
    ///
    /// A list of tags that came wrong takes the tags off every bookmark, and
    /// no `since` sends them again, as no bookmark changed. So this is true
    /// when there are stale tags, and when a tag that the server has on some
    /// bookmark takes a remote id, as it does when the good list is back: a
    /// tag of the library found by its name, or a new one.
    ///
    /// The same list again needs nothing, even with remote tags whose names
    /// differ only by case.
    pub fn needs_complete_pull(&self) -> bool {
        self.needs_complete_pull
    }

    /// Deletes the tags that left the account and that no item has, and says
    /// how many.
    ///
    /// Called once the stale tags are off. A tag that an item still has stays,
    /// only in Lectern: an item that is only here, or one that was spared. So
    /// does a tag that came back to the account meanwhile, under another id. A
    /// tag created in Lectern and never pushed did not leave the account, so
    /// it is never deleted, even with no item.
    pub fn delete_unused(self, transaction: &Transaction<'_>) -> Result<usize, LibraryError> {
        // A tag that left may have the id of another remote tag by now, or have
        // been joined to another one, and then it is not there.
        let mut delete = transaction.prepare_cached(
            "DELETE FROM tags WHERE id = ?1 AND remote_id IS NULL
             AND NOT EXISTS (SELECT 1 FROM item_tags WHERE tag_id = ?1)",
        )?;
        let mut deleted = 0;
        for tag in self.left {
            deleted += delete.execute([tag])?;
        }
        Ok(deleted)
    }
}

/// Brings the tags in line with `account`, the whole list of tags of an
/// Instapaper account. No tag leaves an item, and a list like the last one
/// writes nothing.
///
/// - A tag that left the account has no remote id any more. It is still here,
///   until [`Mirrored::delete_unused`].
/// - A remote tag is found by its id. Else it is the tag only in Lectern with
///   its name, which takes the id and keeps its items; or a new one.
/// - The names follow the server, in their case too, also when tags swap
///   them.
/// - Tags that come to have one name become one, with the items of all: a
///   tag only in Lectern whose name a remote one takes, and remote ones whose
///   names differ only by case. The id of the tag that gave way is gone from
///   the library.
///
/// The answer says what is left for the caller to do, in the same transaction:
///
/// 1. When [`Mirrored::needs_complete_pull`], clear `sync_state.since`. One
///    wrong list takes the tags off every bookmark, and only a complete pull
///    puts them back.
/// 2. Take the [`Mirrored::stale`] tags off their items, but for the items
///    with a tag action in the outbox, whatever it waits for.
/// 3. Call [`Mirrored::delete_unused`].
///
/// The list must be newer than the last tag pushed, or that one would seem
/// gone; and a tag whose rename is still in the outbox goes in it with its
/// local name, or the rename would be undone.
pub fn mirror_account(
    transaction: &Transaction<'_>,
    account: &[remote::Tag],
) -> Result<Mirrored, LibraryError> {
    let mut known = on_instapaper(transaction)?;
    let mut listed = HashSet::new();
    let mut entries = Vec::with_capacity(account.len());
    for tag in account.iter().filter(|tag| listed.insert(tag.id)) {
        let stored = known.remove(&tag.id);
        let name = match (tag.name.trim(), &stored) {
            // No tag can have an empty name: it keeps the one it has.
            ("", Some(stored)) => stored.name.clone(),
            ("", None) => continue,
            (name, _) => name.to_owned(),
        };
        entries.push((tag, name, stored));
    }

    // The tags still here are not in the account.
    let mut stale = Vec::new();
    let mut left = Vec::with_capacity(known.len());
    for tag in known.into_values() {
        stale.extend(leave_account(transaction, tag.id)?);
        left.push(tag.id);
    }

    // First the tags that keep their names, so that of two remote tags with
    // one name, it stays with the one that has it. Then those to rename, and
    // last the new ones, when every name that a tag left is free.
    entries.sort_by_key(|(_, name, stored)| match stored {
        Some(stored) if stored.name.eq_ignore_ascii_case(name) => 0,
        Some(_) => 1,
        None => 2,
    });

    // Each name has its tag, and whether that one took a remote id just now.
    let mut settled: HashMap<String, (TagId, bool)> = HashMap::new();
    let mut linked_in_use = false;
    for (theirs, name, stored) in entries {
        match (settled.entry(name.to_ascii_lowercase()), stored) {
            (Entry::Occupied(same), Some(tag)) => {
                join(transaction, tag.id, same.get().0, &mut stale)?;
            }
            // It has no tag of its own, so it comes here in every cycle: it
            // only counts with the one that stands for it.
            (Entry::Occupied(same), None) => linked_in_use |= same.get().1 && theirs.count > 0,
            (Entry::Vacant(place), stored) => {
                let linked = stored.is_none();
                let tag = match stored {
                    Some(tag) => tag,
                    None => adopt(transaction, theirs.id, &name)?,
                };
                linked_in_use |= linked && theirs.count > 0;
                if tag.name != name {
                    free_name(transaction, &name, tag.id, &mut stale)?;
                    set_name(transaction, tag.id, &name)?;
                }
                place.insert((tag.id, linked));
            }
        }
    }
    Ok(Mirrored {
        needs_complete_pull: linked_in_use || !stale.is_empty(),
        stale,
        left,
    })
}

/// Takes every tag off Instapaper, for a change of account (DEC-053).
///
/// One that Instapaper has is deleted when no item has it, and otherwise
/// stays, only in Lectern. One never pushed stays too, even with no item.
///
/// The caller first deletes the items of the account that leaves, and makes
/// local the ones that stay, in the same transaction. In another order, a tag
/// that only the old account used would stay behind, with no item: so, while
/// a bookmark still has a tag of the account, this fails with
/// [`LibraryError::Statement`], a bug of the caller, who drops the
/// transaction.
pub fn detach_all(transaction: &Transaction<'_>) -> Result<(), LibraryError> {
    let mirrored = mirror_account(transaction, &[])?;
    if !mirrored.stale.is_empty() {
        tracing::warn!("the tags cannot leave an account before its bookmarks");
        return Err(LibraryError::Statement);
    }
    mirrored.delete_unused(transaction)?;
    Ok(())
}

/// The tags that have a remote id, by it.
fn on_instapaper(connection: &Connection) -> Result<BTreeMap<remote::TagId, Tag>, LibraryError> {
    let mut statement = connection.prepare_cached(&format!(
        "SELECT {COLUMNS} FROM tags WHERE remote_id IS NOT NULL"
    ))?;
    let tags = statement.query_map([], |row| Ok((row.get(1)?, from_row(row)?)))?;
    Ok(tags.collect::<rusqlite::Result<_>>()?)
}

/// Leaves a tag only in Lectern, and answers with the bookmarks that have it.
fn leave_account(connection: &Connection, tag: TagId) -> Result<Vec<StaleTag>, LibraryError> {
    connection
        .prepare_cached("UPDATE tags SET remote_id = NULL WHERE id = ?1")?
        .execute([tag])?;
    let mut statement = connection.prepare_cached(
        "SELECT items.id FROM item_tags JOIN items ON items.id = item_tags.item_id
         WHERE item_tags.tag_id = ?1 AND items.remote_id IS NOT NULL ORDER BY items.id",
    )?;
    let stale = statement.query_map([tag], |row| {
        Ok(StaleTag {
            item: row.get(0)?,
            tag,
        })
    })?;
    Ok(stale.collect::<rusqlite::Result<_>>()?)
}

/// Frees `name` for the tag `taker`, in [`mirror_account`].
///
/// A tag only in Lectern that has it becomes one with the taker. One of the
/// account is still to be renamed or joined: until then it gets a name that
/// no tag can have, as the names are stored without spaces around them.
fn free_name(
    connection: &Connection,
    name: &str,
    taker: TagId,
    stale: &mut Vec<StaleTag>,
) -> Result<(), LibraryError> {
    match find_by_name(connection, name)? {
        Some(holder) if holder.id == taker => Ok(()),
        Some(holder) if holder.remote_id.is_none() => join(connection, holder.id, taker, stale),
        Some(holder) => set_name(connection, holder.id, &format!(" {}", holder.id.0)),
        None => Ok(()),
    }
}

/// Makes the tag `from` one with `into`, which gets its items and its stale
/// tags. An item that had both has `into` of its own, so it is not stale.
fn join(
    connection: &Connection,
    from: TagId,
    into: TagId,
    stale: &mut Vec<StaleTag>,
) -> Result<(), LibraryError> {
    connection
        .prepare_cached(
            "UPDATE item_tags SET tag_id = ?2 WHERE tag_id = ?1
             AND item_id NOT IN (SELECT item_id FROM item_tags WHERE tag_id = ?2)",
        )?
        .execute([from, into])?;
    let had_both = connection
        .prepare_cached("SELECT item_id FROM item_tags WHERE tag_id = ?1")?
        .query_map([from], |row| row.get(0))?
        .collect::<rusqlite::Result<HashSet<ItemId>>>()?;
    stale.retain(|stale| stale.tag != from || !had_both.contains(&stale.item));
    for stale in stale.iter_mut().filter(|stale| stale.tag == from) {
        stale.tag = into;
    }
    // The cascade takes the tag off the items that had both.
    connection
        .prepare_cached("DELETE FROM tags WHERE id = ?1")?
        .execute([from])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::instapaper::fake::{FakeInstapaper, NewBookmark};
    use crate::library::connection::Library;
    use crate::library::items;

    type TestResult = Result<(), LibraryError>;

    /// Runs `test` with the connection of a library in memory. An assertion
    /// that fails in it prints its message, and answers `Closed`.
    async fn on_library<F>(test: F) -> TestResult
    where
        F: FnOnce(&mut Connection) -> TestResult + Send + 'static,
    {
        Library::open_in_memory().await?.call(test).await
    }

    /// Adds an item only in Lectern.
    fn add_item(connection: &Connection, id: i64) -> Result<ItemId, LibraryError> {
        connection.execute(
            "INSERT INTO items (id, origin, residence, saved_at) VALUES (?1, 'url', 'local', 0)",
            [id],
        )?;
        Ok(ItemId(id))
    }

    /// Puts a tag on an item by plain SQL.
    fn link(connection: &Connection, item: ItemId, tag: TagId) -> TestResult {
        connection.execute(
            "INSERT INTO item_tags (item_id, tag_id) VALUES (?1, ?2)",
            (item, tag),
        )?;
        Ok(())
    }

    /// The items that the full-text search finds by a word of their tags.
    fn search(connection: &Connection, word: &str) -> Result<Vec<i64>, LibraryError> {
        let mut statement = connection
            .prepare("SELECT rowid FROM items_fts WHERE items_fts MATCH ?1 ORDER BY rowid")?;
        let ids = statement.query_map([format!("tags:{word}")], |row| row.get(0))?;
        Ok(ids.collect::<rusqlite::Result<_>>()?)
    }

    // --- Names ---------------------------------------------------------------

    #[tokio::test]
    async fn a_tag_is_created_once_by_name() -> TestResult {
        on_library(|connection| {
            let rust = create(connection, "  Rust ")?;
            let tag = Tag {
                id: rust,
                remote_id: None,
                name: "Rust".to_owned(),
            };
            assert_eq!(get(connection, rust)?, tag);
            for name in ["Rust", "rust", " RUST\n"] {
                assert_eq!(find_by_name(connection, name)?, Some(tag.clone()), "{name}");
                assert_eq!(
                    create(connection, name),
                    Err(LibraryError::Duplicate),
                    "{name}"
                );
            }
            assert_eq!(find_by_name(connection, "Ru")?, None);
            assert_eq!(get(connection, TagId(99)), Err(LibraryError::NotFound));
            for empty in ["", " \t"] {
                assert_eq!(create(connection, empty), Err(LibraryError::Statement));
            }
            Ok(())
        })
        .await
    }

    /// Outside a transaction, SQLite commits as the statement ends: a commit
    /// that fails must reach the caller, or the tag would seem created.
    #[tokio::test]
    async fn a_tag_that_could_not_be_saved_is_an_error() -> Result<(), Box<dyn std::error::Error>> {
        let folder = tempfile::tempdir()?;
        let path = folder.path().join("library.sqlite");
        let library = Library::open(&path).await?;
        let created = library
            .call(move |connection| {
                // Without WAL, a commit waits for the readers to leave: here,
                // it fails at once.
                connection.pragma_update(None, "journal_mode", "delete")?;
                connection.busy_timeout(std::time::Duration::ZERO)?;
                let reader = Connection::open(path)?;
                reader.execute_batch("BEGIN; SELECT count(*) FROM tags;")?;
                let created = create(connection, "Rust");
                reader.execute_batch("COMMIT")?;
                assert_eq!(list(connection)?, []);
                Ok(created)
            })
            .await?;
        assert_eq!(
            created,
            Err(LibraryError::Sqlite {
                code: rusqlite::ffi::SQLITE_BUSY
            })
        );
        Ok(())
    }

    #[tokio::test]
    async fn a_rename_keeps_the_items_and_the_names_unique() -> TestResult {
        on_library(|connection| {
            let item = add_item(connection, 1)?;
            let (rust, go) = (create(connection, "Rust")?, create(connection, "Go")?);
            link(connection, item, rust)?;

            assert_eq!(rename(connection, rust, " Ferris "), Ok(true));
            assert_eq!(get(connection, rust)?.name, "Ferris");
            assert_eq!(search(connection, "ferris")?, [1]);
            assert_eq!(search(connection, "rust")?, Vec::<i64>::new());

            // Only the case changes: the name is still its own.
            assert_eq!(rename(connection, rust, "FERRIS"), Ok(true));
            assert_eq!(get(connection, rust)?.name, "FERRIS");

            assert_eq!(rename(connection, rust, "go"), Err(LibraryError::Duplicate));
            assert_eq!(rename(connection, rust, " "), Err(LibraryError::Statement));
            assert_eq!(get(connection, rust)?.name, "FERRIS");
            assert_eq!(get(connection, go)?.name, "Go");
            assert_eq!(
                rename(connection, TagId(99), "Zig"),
                Err(LibraryError::NotFound)
            );
            Ok(())
        })
        .await
    }

    #[tokio::test]
    async fn a_rename_to_the_same_name_writes_nothing() -> TestResult {
        on_library(|connection| {
            let item = add_item(connection, 1)?;
            let rust = create(connection, "Rust")?;
            link(connection, item, rust)?;

            // SQLite counts the writes of the triggers too.
            let before = connection.total_changes();
            assert_eq!(rename(connection, rust, "Rust "), Ok(false));
            assert_eq!(connection.total_changes(), before);
            Ok(())
        })
        .await
    }

    // --- Lists ---------------------------------------------------------------

    /// The names and the counts of a list, in its order.
    fn counts(tags: &[TagCount]) -> Vec<(&str, u32)> {
        tags.iter()
            .map(|TagCount { tag, items }| (tag.name.as_str(), *items))
            .collect()
    }

    #[tokio::test]
    async fn the_list_counts_the_archived_items_and_the_unused_tags() -> TestResult {
        on_library(|connection| {
            assert_eq!(list(connection)?, []);
            for (name, items) in [("zig", 0), ("Go", 1), ("rust", 3), ("Ada", 1), ("C", 0)] {
                let tag = create(connection, name)?;
                for id in 1..=items {
                    connection.execute(
                        "INSERT INTO items (id, origin, residence, saved_at)
                         VALUES (?1, 'url', 'local', 0) ON CONFLICT (id) DO NOTHING",
                        [id],
                    )?;
                    link(connection, ItemId(id), tag)?;
                }
            }
            connection.execute("UPDATE items SET archived = 1 WHERE id > 1", [])?;

            let tags = list(connection)?;
            assert_eq!(
                counts(&tags),
                [("rust", 3), ("Ada", 1), ("Go", 1), ("C", 0), ("zig", 0)]
            );
            let rust = find_by_name(connection, "rust")?;
            assert_eq!(tags.first().map(|count| &count.tag), rust.as_ref());

            // An item deleted takes its place in the counts with it.
            connection.execute("DELETE FROM items WHERE id = 3", [])?;
            assert_eq!(counts(&list(connection)?).first(), Some(&("rust", 2)));
            Ok(())
        })
        .await
    }

    #[tokio::test]
    async fn a_prefix_completes_the_names() -> TestResult {
        on_library(|connection| {
            for name in [
                "Rust", "rustic", "trust", "Água", "agua", "100%", "100 days", "a_b", "axb", r"\o/",
            ] {
                create(connection, name)?;
            }
            let item = add_item(connection, 1)?;
            for used in ["rustic", "axb"] {
                let tag = find_by_name(connection, used)?.ok_or(LibraryError::NotFound)?;
                link(connection, item, tag.id)?;
            }

            let cases: [(&str, &[(&str, u32)]); 12] = [
                ("ru", &[("rustic", 1), ("Rust", 0)]),
                ("RUST", &[("rustic", 1), ("Rust", 0)]),
                (" rusti", &[("rustic", 1)]),
                // The case of a letter out of ASCII, too.
                ("ág", &[("Água", 0)]),
                ("ÁGUA", &[("Água", 0)]),
                // The characters that a LIKE would take for wildcards.
                ("%", &[]),
                ("100%", &[("100%", 0)]),
                ("a_", &[("a_b", 0)]),
                ("_", &[]),
                (r"\", &[(r"\o/", 0)]),
                // A space inside a name counts.
                ("100 ", &[("100 days", 0)]),
                ("rust ", &[]),
            ];
            for (prefix, expected) in cases {
                assert_eq!(
                    counts(&complete(connection, prefix, 10)?),
                    expected,
                    "{prefix:?}"
                );
            }
            Ok(())
        })
        .await
    }

    #[tokio::test]
    async fn a_completion_stops_at_its_limit() -> TestResult {
        on_library(|connection| {
            for name in ["b", "a", "c"] {
                create(connection, name)?;
            }
            let item = add_item(connection, 1)?;
            let last = find_by_name(connection, "c")?.ok_or(LibraryError::NotFound)?;
            link(connection, item, last.id)?;

            // Nothing typed yet: the most used.
            assert_eq!(counts(&complete(connection, "", 2)?), [("c", 1), ("a", 0)]);
            assert_eq!(complete(connection, " ", 10)?, list(connection)?);
            assert_eq!(complete(connection, "", 0)?, []);
            // The limit counts the tags that match, not those looked at.
            assert_eq!(counts(&complete(connection, "b", 1)?), [("b", 0)]);
            Ok(())
        })
        .await
    }

    // --- The tags of an item -------------------------------------------------

    /// Creates a tag per name, and returns their ids in the same order.
    fn create_all<const N: usize>(
        connection: &Connection,
        names: [&str; N],
    ) -> Result<[TagId; N], LibraryError> {
        let mut ids = [TagId(0); N];
        for (id, name) in ids.iter_mut().zip(names) {
            *id = create(connection, name)?;
        }
        Ok(ids)
    }

    /// The names of an item's tags.
    fn names(connection: &Connection, item: ItemId) -> Result<Vec<String>, LibraryError> {
        let tags = of_item(connection, item)?;
        Ok(tags.into_iter().map(|tag| tag.name).collect())
    }

    /// Starts to log what is written in `item_tags`, for [`logged`].
    fn log_links(connection: &Connection) -> TestResult {
        Ok(connection.execute_batch(
            "CREATE TEMP TABLE log (change TEXT, item INTEGER, tag INTEGER);
             CREATE TEMP TRIGGER log_insert AFTER INSERT ON main.item_tags BEGIN
                 INSERT INTO log VALUES ('put', NEW.item_id, NEW.tag_id);
             END;
             CREATE TEMP TRIGGER log_update AFTER UPDATE ON main.item_tags BEGIN
                 INSERT INTO log VALUES ('move', NEW.item_id, NEW.tag_id);
             END;
             CREATE TEMP TRIGGER log_delete AFTER DELETE ON main.item_tags BEGIN
                 INSERT INTO log VALUES ('take', OLD.item_id, OLD.tag_id);
             END;",
        )?)
    }

    /// The changes of `item_tags` since [`log_links`] or the last call: what
    /// was done, on which item, with which tag.
    fn logged(connection: &Connection) -> Result<Vec<(String, ItemId, TagId)>, LibraryError> {
        let mut statement =
            connection.prepare("SELECT change, item, tag FROM log ORDER BY change, item, tag")?;
        let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
        let changes = rows.collect::<rusqlite::Result<_>>()?;
        connection.execute("DELETE FROM log", [])?;
        Ok(changes)
    }

    #[tokio::test]
    async fn a_tag_goes_on_and_off_an_item() -> TestResult {
        on_library(|connection| {
            let (item, other) = (add_item(connection, 1)?, add_item(connection, 2)?);
            let [rust, go] = create_all(connection, ["rust", "Go"])?;

            assert_eq!(of_item(connection, item)?, []);
            assert_eq!(add_to_item(connection, item, rust), Ok(true));
            assert_eq!(add_to_item(connection, item, go), Ok(true));
            assert_eq!(add_to_item(connection, item, rust), Ok(false));
            assert_eq!(names(connection, item)?, ["Go", "rust"]);
            assert_eq!(names(connection, other)?, Vec::<String>::new());
            assert_eq!(search(connection, "rust")?, [1]);

            assert_eq!(remove_from_item(connection, item, rust), Ok(true));
            assert_eq!(remove_from_item(connection, item, rust), Ok(false));
            assert_eq!(names(connection, item)?, ["Go"]);
            assert_eq!(search(connection, "rust")?, Vec::<i64>::new());
            // The tag itself stays.
            assert_eq!(get(connection, rust)?.name, "rust");

            for (item, tag) in [(ItemId(99), go), (item, TagId(99))] {
                assert_eq!(
                    add_to_item(connection, item, tag),
                    Err(LibraryError::NotFound)
                );
            }
            Ok(())
        })
        .await
    }

    #[tokio::test]
    async fn setting_the_tags_of_an_item_writes_only_the_difference() -> TestResult {
        on_library(|connection| {
            let (item, other) = (add_item(connection, 1)?, add_item(connection, 2)?);
            let [a, b, c] = create_all(connection, ["a", "b", "c"])?;
            link(connection, other, a)?;
            log_links(connection)?;
            let transaction = connection.transaction()?;

            assert_eq!(set_for_item(&transaction, item, &[b, a, b]), Ok(true));
            assert_eq!(names(&transaction, item)?, ["a", "b"]);
            let put = |tag| ("put".to_owned(), item, tag);
            let take = |tag| ("take".to_owned(), item, tag);
            assert_eq!(logged(&transaction)?, [put(a), put(b)]);

            assert_eq!(set_for_item(&transaction, item, &[c, b]), Ok(true));
            assert_eq!(names(&transaction, item)?, ["b", "c"]);
            assert_eq!(logged(&transaction)?, [put(c), take(a)]);
            assert_eq!(search(&transaction, "c")?, [1]);

            // The same tags, in any order, write nothing at all: SQLite counts
            // the writes of the triggers, and so of the index, too. The commit
            // writes what the index still held of the changes above.
            transaction.commit()?;
            let transaction = connection.transaction()?;
            let before = transaction.total_changes();
            for same in [[b, c, c], [c, b, b]] {
                assert_eq!(set_for_item(&transaction, item, &same), Ok(false));
            }
            assert_eq!(transaction.total_changes(), before);

            assert_eq!(set_for_item(&transaction, item, &[]), Ok(true));
            assert_eq!(logged(&transaction)?, [take(b), take(c)]);
            // The other item was never touched.
            assert_eq!(names(&transaction, other)?, ["a"]);
            assert_eq!(search(&transaction, "a")?, [2]);
            Ok(transaction.commit()?)
        })
        .await
    }

    #[tokio::test]
    async fn an_unknown_item_or_tag_changes_no_tag() -> TestResult {
        on_library(|connection| {
            let item = add_item(connection, 1)?;
            let [a, b] = create_all(connection, ["a", "b"])?;
            link(connection, item, a)?;
            log_links(connection)?;
            let transaction = connection.transaction()?;
            assert_eq!(
                set_for_item(&transaction, item, &[b, TagId(99)]),
                Err(LibraryError::NotFound)
            );
            // Whatever the list, even an empty one.
            for tags in [&[a][..], &[]] {
                assert_eq!(
                    set_for_item(&transaction, ItemId(99), tags),
                    Err(LibraryError::NotFound)
                );
            }
            // Nothing changed, even if the caller goes on and commits.
            transaction.commit()?;
            assert_eq!(names(connection, item)?, ["a"]);
            assert_eq!(logged(connection)?, []);
            assert_eq!(search(connection, "a")?, [1]);
            assert_eq!(search(connection, "b")?, Vec::<i64>::new());
            Ok(())
        })
        .await
    }

    // --- The tags of a bookmark ----------------------------------------------

    /// Tags as Instapaper sends them.
    fn remote_tags<const N: usize>(tags: [(i64, &str); N]) -> Vec<remote::Tag> {
        tags.into_iter()
            .map(|(id, name)| remote::Tag {
                id: remote::TagId(id),
                name: name.to_owned(),
                slug: String::new(),
                count: 0,
            })
            .collect()
    }

    /// Creates a tag that is on Instapaper too.
    fn create_remote(
        connection: &Connection,
        remote_id: i64,
        name: &str,
    ) -> Result<TagId, LibraryError> {
        let id = create(connection, name)?;
        connection.execute(
            "UPDATE tags SET remote_id = ?2 WHERE id = ?1",
            (id, remote_id),
        )?;
        Ok(id)
    }

    /// Every tag of the library: its id, its remote id and its name.
    fn stored(connection: &Connection) -> Result<Vec<(TagId, Option<i64>, String)>, LibraryError> {
        let mut statement =
            connection.prepare("SELECT id, remote_id, name FROM tags ORDER BY id")?;
        let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The last id given to a tag: an insert uses one up even when it finds
    /// the tag there, and `total_changes` does not count it.
    fn last_id(connection: &Connection) -> Result<i64, LibraryError> {
        Ok(connection.query_row(
            "SELECT seq FROM sqlite_sequence WHERE name = 'tags'",
            [],
            |row| row.get(0),
        )?)
    }

    /// A tag as [`stored`] gives it.
    fn row(id: TagId, remote_id: Option<i64>, name: &str) -> (TagId, Option<i64>, String) {
        (id, remote_id, name.to_owned())
    }

    #[tokio::test]
    async fn a_pushed_tag_records_its_remote_id() -> TestResult {
        on_library(|connection| {
            let [rust, go] = create_all(connection, ["Rust", "Go"])?;
            assert_eq!(set_remote_id(connection, rust, remote::TagId(9)), Ok(()));
            // The same id again writes nothing; another one is a bug.
            let before = connection.total_changes();
            assert_eq!(set_remote_id(connection, rust, remote::TagId(9)), Ok(()));
            assert_eq!(connection.total_changes(), before);
            assert_eq!(
                set_remote_id(connection, rust, remote::TagId(10)),
                Err(LibraryError::Statement)
            );
            assert_eq!(
                set_remote_id(connection, go, remote::TagId(9)),
                Err(LibraryError::Duplicate)
            );
            assert_eq!(
                set_remote_id(connection, TagId(99), remote::TagId(8)),
                Err(LibraryError::NotFound)
            );
            assert_eq!(
                stored(connection)?,
                [row(rust, Some(9), "Rust"), row(go, None, "Go")]
            );
            Ok(())
        })
        .await
    }

    #[tokio::test]
    async fn a_bookmarks_tags_are_found_adopted_or_created() -> TestResult {
        on_library(|connection| {
            let (item, pulled) = (add_item(connection, 1)?, add_item(connection, 2)?);
            let known = create_remote(connection, 5, "Rust")?;
            let local = create(connection, "cooking")?;
            link(connection, item, local)?;

            let transaction = connection.transaction()?;
            // The remote 5 was renamed since the last list of the account.
            let tags = remote_tags([(5, "Ferris"), (6, "Cooking"), (7, " New "), (8, " ")]);
            let ids = mirror_bookmark(&transaction, &tags)?;
            set_for_item(&transaction, pulled, &ids)?;
            transaction.commit()?;

            let new = find_by_name(connection, "New")?.ok_or(LibraryError::NotFound)?;
            assert_eq!(ids, [known, local, new.id]);
            assert_eq!(
                stored(connection)?,
                [
                    row(known, Some(5), "Rust"),
                    row(local, Some(6), "cooking"),
                    row(new.id, Some(7), "New"),
                ]
            );
            assert_eq!(names(connection, item)?, ["cooking"]);
            assert_eq!(names(connection, pulled)?, ["cooking", "New", "Rust"]);

            // The same bookmark again: nothing to write.
            let transaction = connection.transaction()?;
            let before = transaction.total_changes();
            let again = mirror_bookmark(&transaction, &tags)?;
            assert_eq!(set_for_item(&transaction, pulled, &again), Ok(false));
            assert_eq!(again, ids);
            assert_eq!(transaction.total_changes(), before);
            Ok(())
        })
        .await
    }

    #[tokio::test]
    async fn a_bookmark_takes_no_remote_id_from_a_tag() -> TestResult {
        on_library(|connection| {
            let item = add_item(connection, 1)?;
            let rust = create_remote(connection, 5, "Rust")?;
            let transaction = connection.transaction()?;
            // Deleted and made again, or renamed and another one made: only
            // the list of the account tells. And two that differ by case.
            let tags = remote_tags([(9, "Rust"), (10, "rust"), (11, "Go"), (12, "GO")]);
            let ids = mirror_bookmark(&transaction, &tags)?;
            set_for_item(&transaction, item, &ids)?;
            transaction.commit()?;

            let go = find_by_name(connection, "Go")?.ok_or(LibraryError::NotFound)?;
            assert_eq!(ids, [rust, rust, go.id, go.id]);
            assert_eq!(names(connection, item)?, ["Go", "Rust"]);
            assert_eq!(
                stored(connection)?,
                [row(rust, Some(5), "Rust"), row(go.id, Some(11), "Go")]
            );

            // The same bookmark again writes nothing, and uses up no id.
            let (changes, last) = (connection.total_changes(), last_id(connection)?);
            let transaction = connection.transaction()?;
            assert_eq!(mirror_bookmark(&transaction, &tags)?, ids);
            transaction.commit()?;
            assert_eq!(connection.total_changes(), changes);
            assert_eq!(last_id(connection)?, last);
            Ok(())
        })
        .await
    }

    // --- The tags of the account ---------------------------------------------

    /// Adds an item that has a bookmark on Instapaper.
    fn add_bookmark(connection: &Connection, id: i64) -> Result<ItemId, LibraryError> {
        connection.execute(
            "INSERT INTO items (id, origin, residence, remote_id, saved_at)
             VALUES (?1, 'instapaper', 'instapaper', ?1 + 500, 0)",
            [id],
        )?;
        Ok(ItemId(id))
    }

    /// Mirrors an account with these tags in a transaction of its own.
    fn mirror<const N: usize>(
        connection: &mut Connection,
        tags: [(i64, &str); N],
    ) -> Result<Vec<StaleTag>, LibraryError> {
        let transaction = connection.transaction()?;
        let mirrored = mirror_account(&transaction, &remote_tags(tags))?;
        transaction.commit()?;
        Ok(mirrored.stale)
    }

    /// Brings the tags of the account as the pull does, sparing the items
    /// `spared`, and says how many tags were deleted.
    fn pull_tags(
        transaction: &Transaction<'_>,
        account: &[remote::Tag],
        spared: &[ItemId],
    ) -> Result<usize, LibraryError> {
        let mirrored = mirror_account(transaction, account)?;
        for stale in &mirrored.stale {
            if !spared.contains(&stale.item) {
                remove_from_item(transaction, stale.item, stale.tag)?;
            }
        }
        mirrored.delete_unused(transaction)
    }

    #[tokio::test]
    async fn the_account_creates_renames_and_lets_go_of_tags() -> TestResult {
        on_library(|connection| {
            let item = add_bookmark(connection, 1)?;
            let rust = create_remote(connection, 5, "Rust")?;
            let go = create_remote(connection, 6, "Go")?;
            let local = create(connection, "local")?;
            for tag in [rust, go, local] {
                link(connection, item, tag)?;
            }

            let stale = mirror(connection, [(7, " New "), (5, "Ferris")])?;
            assert_eq!(stale, [StaleTag { item, tag: go }]);
            let new = find_by_name(connection, "New")?.ok_or(LibraryError::NotFound)?;
            let after = [
                row(rust, Some(5), "Ferris"),
                // Gone from the account, and still in the library.
                row(go, None, "Go"),
                row(local, None, "local"),
                row(new.id, Some(7), "New"),
            ];
            assert_eq!(stored(connection)?, after);
            assert_eq!(names(connection, item)?, ["Ferris", "Go", "local"]);
            assert_eq!(search(connection, "ferris")?, [1]);

            // The same account, in any order, writes nothing in any table, and
            // uses up no id.
            let (changes, last) = (connection.total_changes(), last_id(connection)?);
            for same in [[(7, "New"), (5, "Ferris")], [(5, "Ferris"), (7, "New")]] {
                assert_eq!(mirror(connection, same)?, []);
            }
            assert_eq!(connection.total_changes(), changes);
            assert_eq!(last_id(connection)?, last);
            assert_eq!(stored(connection)?, after);
            Ok(())
        })
        .await
    }

    #[tokio::test]
    async fn only_the_items_with_a_bookmark_have_stale_tags() -> TestResult {
        on_library(|connection| {
            let bookmark = add_bookmark(connection, 1)?;
            let local = add_item(connection, 2)?;
            let unpushed = add_item(connection, 3)?;
            let archived = add_bookmark(connection, 4)?;
            connection.execute_batch(
                "UPDATE items SET residence = 'instapaper' WHERE id = 3;
                 UPDATE items SET archived = 1 WHERE id = 4;",
            )?;
            let rust = create_remote(connection, 5, "Rust")?;
            let go = create_remote(connection, 6, "Go")?;
            for item in [bookmark, local, unpushed, archived] {
                link(connection, item, rust)?;
            }
            link(connection, bookmark, go)?;

            // Every tag of the account was deleted: nothing is lost here. The
            // archived bookmark has a stale tag like any other.
            let stale = mirror(connection, [])?;
            assert_eq!(
                stale,
                [(bookmark, rust), (archived, rust), (bookmark, go)]
                    .map(|(item, tag)| StaleTag { item, tag })
            );
            assert_eq!(names(connection, bookmark)?, ["Go", "Rust"]);
            assert_eq!(names(connection, local)?, ["Rust"]);
            assert_eq!(names(connection, unpushed)?, ["Rust"]);
            // They are only in Lectern now, so they are told once.
            assert_eq!(mirror(connection, [])?, []);
            Ok(())
        })
        .await
    }

    #[tokio::test]
    async fn a_remote_tag_adopts_the_local_one_with_its_name() -> TestResult {
        on_library(|connection| {
            let item = add_bookmark(connection, 1)?;
            let [rust, go] = create_all(connection, ["rust", "Go"])?;
            link(connection, item, rust)?;
            link(connection, item, go)?;

            // With the very same name, only the remote id is written: the
            // items are not indexed again, and no id is used up.
            let (changes, last) = (connection.total_changes(), last_id(connection)?);
            assert_eq!(mirror(connection, [(6, "Go")])?, []);
            assert_eq!(connection.total_changes(), changes + 1);
            assert_eq!(last_id(connection)?, last);

            // The name follows the server, in its case too.
            assert_eq!(mirror(connection, [(5, "Rust"), (6, "Go")])?, []);
            assert_eq!(
                stored(connection)?,
                [row(rust, Some(5), "Rust"), row(go, Some(6), "Go")]
            );
            assert_eq!(names(connection, item)?, ["Go", "Rust"]);
            Ok(())
        })
        .await
    }

    #[tokio::test]
    async fn a_tag_deleted_and_made_again_keeps_its_items() -> TestResult {
        on_library(|connection| {
            let item = add_bookmark(connection, 1)?;
            let rust = create_remote(connection, 5, "Rust")?;
            link(connection, item, rust)?;

            // The new tag has no bookmark on the server, which the caller
            // learns from the answer.
            let stale = mirror(connection, [(9, "rust")])?;
            assert_eq!(stale, [StaleTag { item, tag: rust }]);
            assert_eq!(stored(connection)?, [row(rust, Some(9), "rust")]);
            assert_eq!(names(connection, item)?, ["rust"]);
            Ok(())
        })
        .await
    }

    #[tokio::test]
    async fn remote_tags_may_swap_their_names() -> TestResult {
        on_library(|connection| {
            let (first, second) = (add_bookmark(connection, 1)?, add_bookmark(connection, 2)?);
            let rust = create_remote(connection, 5, "Rust")?;
            let go = create_remote(connection, 6, "Go")?;
            link(connection, first, rust)?;
            link(connection, second, go)?;

            assert_eq!(mirror(connection, [(5, "Go"), (6, "Rust")])?, []);
            assert_eq!(
                stored(connection)?,
                [row(rust, Some(5), "Go"), row(go, Some(6), "Rust")]
            );
            assert_eq!(search(connection, "go")?, [1]);
            assert_eq!(search(connection, "rust")?, [2]);

            // The name a tag waits under is free, even with a tag named like
            // its id.
            let numbers = [rust, go].map(|tag| tag.0.to_string());
            for number in &numbers {
                create(connection, number)?;
            }
            for (a, b) in [("Rust", "Go"), ("Go", "Rust")] {
                assert_eq!(mirror(connection, [(5, a), (6, b)])?, []);
                assert_eq!(names(connection, first)?, [a]);
                assert_eq!(names(connection, second)?, [b]);
            }
            for number in &numbers {
                assert!(find_by_name(connection, number)?.is_some(), "{number}");
            }

            // A name left by a tag goes to a new one, which takes none of its
            // items, whichever comes first in the list.
            assert_eq!(
                mirror(connection, [(9, "Go"), (5, "Zig"), (6, "Rust")])?,
                []
            );
            assert_eq!(names(connection, first)?, ["Zig"]);
            let new = find_by_name(connection, "Go")?;
            assert_eq!(new.and_then(|tag| tag.remote_id), Some(remote::TagId(9)));
            assert_eq!(search(connection, "go")?, Vec::<i64>::new());
            Ok(())
        })
        .await
    }

    #[tokio::test]
    async fn a_remote_rename_onto_a_name_of_the_library_joins_the_tags() -> TestResult {
        on_library(|connection| {
            let items = [1, 2, 3].map(|id| add_bookmark(connection, id));
            let [only_rust, only_ferris, both] = items;
            let (only_rust, only_ferris, both) = (only_rust?, only_ferris?, both?);
            let rust = create_remote(connection, 5, "Rust")?;
            let ferris = create(connection, "Ferris")?;
            let gone = create_remote(connection, 6, "Crab")?;
            for (item, tag) in [
                (only_rust, rust),
                (only_ferris, ferris),
                (both, rust),
                (both, ferris),
            ] {
                link(connection, item, tag)?;
            }

            // The name of a tag only in Lectern.
            assert_eq!(mirror(connection, [(5, "ferris"), (6, "Crab")])?, []);
            assert_eq!(
                stored(connection)?,
                [row(rust, Some(5), "ferris"), row(gone, Some(6), "Crab")]
            );
            for item in [only_rust, only_ferris, both] {
                assert_eq!(names(connection, item)?, ["ferris"]);
            }
            assert_eq!(search(connection, "ferris")?, [1, 2, 3]);

            // The name of a tag that left the account meanwhile: its items are
            // stale, but for the one that has the other tag as well.
            let last = add_bookmark(connection, 4)?;
            link(connection, last, gone)?;
            link(connection, both, gone)?;
            assert_eq!(
                mirror(connection, [(5, "Crab")])?,
                [StaleTag {
                    item: last,
                    tag: rust
                }]
            );
            assert_eq!(stored(connection)?, [row(rust, Some(5), "Crab")]);
            assert_eq!(search(connection, "crab")?, [1, 2, 3, 4]);
            Ok(())
        })
        .await
    }

    #[tokio::test]
    async fn remote_tags_that_differ_only_by_case_are_one() -> TestResult {
        on_library(|connection| {
            assert_eq!(mirror(connection, [(5, "Rust"), (6, "rust")])?, []);
            let rust = find_by_name(connection, "Rust")?.ok_or(LibraryError::NotFound)?;
            let after = [row(rust.id, Some(5), "Rust")];
            assert_eq!(stored(connection)?, after);
            // The tag stays with the one it stands for, whatever the order.
            let before = connection.total_changes();
            assert_eq!(mirror(connection, [(6, "rust"), (5, "Rust")])?, []);
            assert_eq!(connection.total_changes(), before);

            // Only the case of ASCII letters, as in the schema: these are two.
            let accented = [(5, "Rust"), (8, "Água"), (9, "água")];
            for _ in 0..2 {
                assert_eq!(mirror(connection, accented)?, []);
                let names: Vec<_> = stored(connection)?
                    .into_iter()
                    .map(|(_, remote_id, name)| (remote_id, name))
                    .collect();
                assert_eq!(
                    names,
                    accented.map(|(id, name)| (Some(id), name.to_owned()))
                );
            }
            mirror(connection, [(5, "Rust")])?;
            connection.execute("DELETE FROM tags WHERE remote_id IS NULL", [])?;

            // One that comes to it by a rename brings its items.
            let item = add_bookmark(connection, 1)?;
            let go = create_remote(connection, 7, "Go")?;
            link(connection, item, go)?;
            assert_eq!(mirror(connection, [(7, "RUST"), (5, "Rust")])?, []);
            assert_eq!(stored(connection)?, after);
            assert_eq!(names(connection, item)?, ["Rust"]);
            Ok(())
        })
        .await
    }

    #[tokio::test]
    async fn an_empty_name_or_a_repeated_tag_does_not_stop_the_list() -> TestResult {
        on_library(|connection| {
            let item = add_bookmark(connection, 1)?;
            let rust = create_remote(connection, 5, "Rust")?;
            link(connection, item, rust)?;
            let account = [
                (8, ""),
                (5, " "),
                (5, "Rust"),
                (5, "Other"),
                (7, "Go"),
                (7, "Go"),
            ];
            assert_eq!(mirror(connection, account)?, []);
            let go = find_by_name(connection, "Go")?.ok_or(LibraryError::NotFound)?;
            assert_eq!(
                stored(connection)?,
                [row(rust, Some(5), "Rust"), row(go.id, Some(7), "Go")]
            );
            assert_eq!(names(connection, item)?, ["Rust"]);

            // The name it keeps is its own, if another one comes to it.
            assert_eq!(mirror(connection, [(7, "rust"), (5, "")])?, []);
            assert_eq!(stored(connection)?, [row(rust, Some(5), "Rust")]);
            Ok(())
        })
        .await
    }

    #[tokio::test]
    async fn a_tag_that_left_the_account_goes_when_no_item_has_it() -> TestResult {
        on_library(|connection| {
            let item = add_bookmark(connection, 1)?;
            let rust = create_remote(connection, 5, "Rust")?;
            let empty = create_remote(connection, 6, "Empty")?;
            let kept = create_remote(connection, 7, "Kept")?;
            for tag in [rust, kept] {
                link(connection, item, tag)?;
            }
            let account = remote_tags([(7, "Kept")]);

            let transaction = connection.transaction()?;
            assert_eq!(pull_tags(&transaction, &account, &[]), Ok(2));
            transaction.commit()?;
            assert_eq!(stored(connection)?, [row(kept, Some(7), "Kept")]);
            assert_eq!(names(connection, item)?, ["Kept"]);
            assert_eq!(search(connection, "rust")?, Vec::<i64>::new());
            for gone in [rust, empty] {
                assert_eq!(get(connection, gone), Err(LibraryError::NotFound));
            }

            // The next pass finds nothing to do, and writes nothing.
            let transaction = connection.transaction()?;
            let before = transaction.total_changes();
            assert_eq!(pull_tags(&transaction, &account, &[]), Ok(0));
            assert_eq!(transaction.total_changes(), before);
            Ok(())
        })
        .await
    }

    #[tokio::test]
    async fn a_tag_that_left_the_account_stays_while_an_item_has_it() -> TestResult {
        on_library(|connection| {
            let local = add_item(connection, 1)?;
            let [pulled, queued] = [2, 3].map(|id| add_bookmark(connection, id));
            let (pulled, queued) = (pulled?, queued?);
            let rust = create_remote(connection, 5, "Rust")?;
            let go = create_remote(connection, 6, "Go")?;
            // An item only in Lectern has one; the other is on a bookmark
            // whose tags have an action in the outbox.
            for (item, tag) in [(local, rust), (pulled, rust), (pulled, go), (queued, go)] {
                link(connection, item, tag)?;
            }

            let transaction = connection.transaction()?;
            assert_eq!(pull_tags(&transaction, &[], &[queued]), Ok(0));
            transaction.commit()?;
            let after = [row(rust, None, "Rust"), row(go, None, "Go")];
            assert_eq!(stored(connection)?, after);
            assert_eq!(names(connection, local)?, ["Rust"]);
            assert_eq!(names(connection, pulled)?, Vec::<String>::new());
            assert_eq!(names(connection, queued)?, ["Go"]);

            // They are tags only in Lectern now, so the next pass leaves them
            // alone, even once they are on no item.
            for (item, tag) in [(local, rust), (queued, go)] {
                remove_from_item(connection, item, tag)?;
            }
            let transaction = connection.transaction()?;
            let before = transaction.total_changes();
            assert_eq!(pull_tags(&transaction, &[], &[]), Ok(0));
            assert_eq!(transaction.total_changes(), before);
            assert_eq!(stored(&transaction)?, after);
            Ok(())
        })
        .await
    }

    #[tokio::test]
    async fn a_tag_never_pushed_stays_even_with_no_item() -> TestResult {
        on_library(|connection| {
            let draft = create(connection, "Draft")?;
            create_remote(connection, 5, "Rust")?;
            let transaction = connection.transaction()?;
            assert_eq!(pull_tags(&transaction, &[], &[]), Ok(1));
            assert_eq!(stored(&transaction)?, [row(draft, None, "Draft")]);
            Ok(())
        })
        .await
    }

    #[tokio::test]
    async fn a_tag_back_on_the_account_stays_with_no_item() -> TestResult {
        on_library(|connection| {
            let item = add_bookmark(connection, 1)?;
            let rust = create_remote(connection, 5, "Rust")?;
            let go = create_remote(connection, 6, "Go")?;
            link(connection, item, rust)?;

            // Made again before the list was read...
            let transaction = connection.transaction()?;
            let mirrored = mirror_account(&transaction, &remote_tags([(9, "Rust")]))?;
            assert_eq!(mirrored.stale, [StaleTag { item, tag: rust }]);
            remove_from_item(&transaction, item, rust)?;
            // ...or after it, so a bookmark of the same cycle brings it.
            assert_eq!(
                mirror_bookmark(&transaction, &remote_tags([(10, "Go")]))?,
                [go]
            );
            assert_eq!(mirrored.delete_unused(&transaction), Ok(0));
            assert_eq!(
                stored(&transaction)?,
                [row(rust, Some(9), "Rust"), row(go, Some(10), "Go")]
            );
            Ok(())
        })
        .await
    }

    #[tokio::test]
    async fn no_tag_is_deleted_from_an_item() -> TestResult {
        on_library(|connection| {
            let item = add_bookmark(connection, 1)?;
            let rust = create_remote(connection, 5, "Rust")?;
            link(connection, item, rust)?;
            let transaction = connection.transaction()?;
            // The caller forgot to take the stale tag off.
            let mirrored = mirror_account(&transaction, &[])?;
            assert_eq!(mirrored.delete_unused(&transaction), Ok(0));
            assert_eq!(names(&transaction, item)?, ["Rust"]);
            Ok(())
        })
        .await
    }

    #[tokio::test]
    async fn the_pull_is_complete_when_a_bookmark_may_lack_a_tag() -> TestResult {
        /// A tag as Instapaper lists it, on `count` bookmarks.
        fn listed(id: i64, name: &str, count: u64) -> remote::Tag {
            remote::Tag {
                id: remote::TagId(id),
                name: name.to_owned(),
                slug: String::new(),
                count,
            }
        }
        on_library(|connection| {
            let (bookmark, local) = (add_bookmark(connection, 1)?, add_item(connection, 2)?);
            let [rust, _, go] = create_all(connection, ["Rust", "Draft", "Go"])?;
            let transaction = connection.transaction()?;
            let needs = |account: &[remote::Tag]| -> Result<bool, LibraryError> {
                let needs = mirror_account(&transaction, account)?.needs_complete_pull();
                // The same list again has nothing more to say.
                let again = mirror_account(&transaction, account)?;
                assert!(!again.needs_complete_pull(), "{account:?}");
                Ok(needs)
            };

            // Nothing to link, or only tags that no bookmark has.
            assert!(!needs(&[])?);
            let mut account = vec![listed(5, "Rust", 0), listed(6, "New", 0)];
            assert!(!needs(&account)?);
            // A tag in use that the library knows by its id, under any name.
            account = vec![listed(5, "Ferris", 3), listed(6, "New", 1)];
            assert!(!needs(&account)?);
            // A tag in use that it did not know: a new one, then one of its own.
            account.push(listed(7, "Zig", 1));
            assert!(needs(&account)?);
            account.push(listed(8, "go", 1));
            assert!(needs(&account)?);
            assert_eq!(get(&transaction, go)?.remote_id, Some(remote::TagId(8)));
            // Two tags that are one here: none in use, then the second one.
            account.push(listed(12, "Eve", 0));
            account.push(listed(13, "EVE", 0));
            assert!(!needs(&account)?);
            account.push(listed(10, "Ada", 0));
            account.push(listed(11, "ADA", 1));
            assert!(needs(&account)?);

            // A tag that leaves: from no item, from one only in Lectern, and
            // from a bookmark.
            account.retain(|tag| tag.name != "Zig");
            assert!(!needs(&account)?);
            link(&transaction, local, go)?;
            account.retain(|tag| tag.name != "go");
            assert!(!needs(&account)?);
            link(&transaction, bookmark, rust)?;
            assert!(needs(&[])?);
            Ok(())
        })
        .await
    }

    /// A cycle of the pull, with what the server answers: the list of tags,
    /// and the bookmarks, none of which changed, so that only a complete pull
    /// brings them. Says whether the list asked for one.
    fn cycle(
        connection: &mut Connection,
        account: &[remote::Tag],
        bookmarks: &[remote::Bookmark],
        complete: bool,
    ) -> Result<bool, LibraryError> {
        let transaction = connection.transaction()?;
        let mirrored = mirror_account(&transaction, account)?;
        let needed = mirrored.needs_complete_pull();
        for stale in &mirrored.stale {
            remove_from_item(&transaction, stale.item, stale.tag)?;
        }
        mirrored.delete_unused(&transaction)?;
        if complete || needed {
            for bookmark in bookmarks {
                let item = transaction.query_row(
                    "SELECT id FROM items WHERE remote_id = ?1",
                    [bookmark.id],
                    |row| row.get(0),
                )?;
                let tags = mirror_bookmark(&transaction, &bookmark.tags)?;
                set_for_item(&transaction, item, &tags)?;
            }
        }
        transaction.commit()?;
        Ok(needed)
    }

    /// Puts a bookmark with these tags on the server, and in the library.
    fn save(
        connection: &Connection,
        server: &FakeInstapaper,
        tags: &[&str],
    ) -> Result<ItemId, LibraryError> {
        let url = format!("https://example.org/{}", server.bookmarks().len());
        let bookmark = tags
            .iter()
            .fold(NewBookmark::url(url), |bookmark, tag| bookmark.tagged(*tag));
        connection.execute(
            "INSERT INTO items (origin, residence, remote_id, saved_at)
             VALUES ('instapaper', 'instapaper', ?1, 0)",
            [server.add_bookmark(bookmark)],
        )?;
        Ok(ItemId(connection.last_insert_rowid()))
    }

    #[tokio::test]
    async fn a_wrong_list_costs_no_bookmark_its_tags() -> TestResult {
        on_library(|connection| {
            let server = FakeInstapaper::new();
            let first = save(connection, &server, &["Rust", "Go"])?;
            let second = save(connection, &server, &["Rust"])?;
            let (account, bookmarks) = (server.tags(), server.bookmarks());
            cycle(connection, &account, &bookmarks, true)?;
            let whole = |connection: &Connection| -> TestResult {
                assert_eq!(names(connection, first)?, ["Go", "Rust"]);
                assert_eq!(names(connection, second)?, ["Rust"]);
                Ok(())
            };
            whole(connection)?;

            // The list comes empty once: the same cycle puts the tags back.
            assert!(cycle(connection, &[], &bookmarks, false)?);
            whole(connection)?;
            assert!(!cycle(connection, &account, &bookmarks, false)?);

            // The bookmarks come without them too: the next good list does.
            let bare: Vec<remote::Bookmark> = bookmarks
                .iter()
                .map(|bookmark| remote::Bookmark {
                    tags: Vec::new(),
                    ..bookmark.clone()
                })
                .collect();
            assert!(cycle(connection, &[], &bare, false)?);
            assert_eq!(list(connection)?, []);
            assert!(cycle(connection, &account, &bookmarks, false)?);
            whole(connection)?;
            assert!(!cycle(connection, &account, &bookmarks, false)?);
            Ok(())
        })
        .await
    }

    /// A server that tells "Rust" from "rust", as the fake does with raw tags:
    /// one of them has no place in the library, and must not ask for a
    /// complete pull in every cycle.
    #[tokio::test]
    async fn tags_that_differ_only_by_case_settle_in_one_cycle() -> TestResult {
        for (start, reversed) in (0..3).flat_map(|start| [(start, false), (start, true)]) {
            on_library(move |connection| {
                let server = FakeInstapaper::new();
                let twins = ["Rust", "rust"].map(|name| server.add_raw_tag(name));
                let items = [&["Rust"][..], &["rust"], &["Rust", "rust"]]
                    .map(|tags| save(connection, &server, tags));
                match start {
                    // The library has no tag...
                    0 => {}
                    // ...one of its own with the name...
                    1 => drop(create(connection, "RUST")?),
                    // ...or both, from when they had other names.
                    _ => {
                        for (twin, name) in twins.iter().zip(["Ferris", "Crab"]) {
                            create_remote(connection, twin.0, name)?;
                        }
                    }
                }
                let (mut account, bookmarks) = (server.tags(), server.bookmarks());
                assert_eq!(account.len(), 2);
                if reversed {
                    account.reverse();
                }

                cycle(connection, &account, &bookmarks, true)?;
                let after = stored(connection)?;
                assert_eq!(after.len(), 1);
                for item in items {
                    assert_eq!(of_item(connection, item?)?.len(), 1);
                }
                let (changes, last) = (connection.total_changes(), last_id(connection)?);
                for _ in 0..2 {
                    assert!(!cycle(connection, &account, &bookmarks, true)?, "{start}");
                }
                assert_eq!(stored(connection)?, after);
                assert_eq!(connection.total_changes(), changes);
                assert_eq!(last_id(connection)?, last);
                Ok(())
            })
            .await?;
        }
        Ok(())
    }

    #[tokio::test]
    async fn a_change_of_account_leaves_the_tags_in_use_here() -> TestResult {
        on_library(|connection| {
            let [leaves, stays] = [1, 2].map(|id| add_bookmark(connection, id));
            let (leaves, stays) = (leaves?, stays?);
            let theirs = create_remote(connection, 5, "Theirs")?;
            let shared = create_remote(connection, 6, "Shared")?;
            create_remote(connection, 7, "Empty")?;
            let draft = create(connection, "Draft")?;
            for (item, tag) in [(leaves, theirs), (leaves, shared), (stays, shared)] {
                link(connection, item, tag)?;
            }

            // With a bookmark of the old account still here, it is too early:
            // the caller drops the transaction, and nothing is lost.
            let before = stored(connection)?;
            for too_early in [&[][..], &[leaves], &[stays]] {
                let transaction = connection.transaction()?;
                for item in too_early {
                    items::delete(&transaction, *item)?;
                }
                assert_eq!(detach_all(&transaction), Err(LibraryError::Statement));
                drop(transaction);
                assert_eq!(stored(connection)?, before);
                assert_eq!(names(connection, stays)?, ["Shared"]);
            }

            let transaction = connection.transaction()?;
            items::delete(&transaction, leaves)?;
            items::set_local_only(&transaction, stays)?;
            detach_all(&transaction)?;
            transaction.commit()?;
            assert_eq!(
                stored(connection)?,
                [row(shared, None, "Shared"), row(draft, None, "Draft")]
            );
            assert_eq!(names(connection, stays)?, ["Shared"]);

            // The new account has a tag with the same name, and the same id
            // for another one.
            let stale = mirror(connection, [(6, "Other"), (9, "shared")])?;
            assert_eq!(stale, []);
            assert_eq!(get(connection, shared)?.remote_id, Some(remote::TagId(9)));
            assert_eq!(names(connection, stays)?, ["shared"]);
            Ok(())
        })
        .await
    }

    /// Every account of up to four tags, with the names `a` to `d` in any
    /// combination, over every library of three tags, each on Instapaper or
    /// only in Lectern, with every choice of items spared. The order of the
    /// list adds nothing: another one is another combination, with the tags
    /// and their names exchanged.
    #[tokio::test]
    async fn any_account_over_any_library_keeps_the_tags_in_use() -> TestResult {
        const NAMES: [&str; 3] = ["a", "b", "c"];
        on_library(|connection| {
            // The bookmark `n` has the tag `n`, which has the remote id `n`.
            for (id, name) in (1..).zip(NAMES) {
                let item = add_bookmark(connection, id)?;
                let tag = create_remote(connection, id, name)?;
                link(connection, item, tag)?;
            }
            create(connection, "never pushed")?;
            let in_set = |set: usize, id: i64| set >> (id - 1) & 1 == 1;
            for case in 0..8 * 625 {
                let (library, names_of_four) = (case % 8, case / 8);
                let account: Vec<(i64, &str)> = [1, 5, 25, 125]
                    .into_iter()
                    .zip(1..)
                    .filter_map(|(place, id)| {
                        let name = ["a", "b", "c", "d"].get(names_of_four / place % 5)?;
                        Some((id, *name))
                    })
                    .collect();
                let name_of = |id: i64| {
                    let mut tags = account.iter();
                    tags.find(|tag| tag.0 == id).map(|tag| tag.1)
                };
                let left = |id: i64| in_set(library, id) && name_of(id).is_none();
                // The bookmark `n` has the tag `n` on the server; none has the 4.
                let tags: Vec<remote::Tag> = account
                    .iter()
                    .flat_map(|tag| remote_tags([*tag]))
                    .map(|tag| remote::Tag {
                        count: u64::from(tag.id.0 < 4),
                        ..tag
                    })
                    .collect();
                // The library takes the id of a tag in use, unless a tag that it
                // knows there has the name already.
                let linked = account.iter().any(|&(id, name)| {
                    let known = |other: &(i64, &str)| in_set(library, other.0) && other.1 == name;
                    id < 4 && !in_set(library, id) && !account.iter().any(known)
                });
                let needed = linked || (1..=3).any(left);

                // Only an item whose tag left the account can be spared.
                let spared_sets =
                    (0..8).filter(|set| (1..=3).all(|id| !in_set(*set, id) || left(id)));
                for spared in spared_sets {
                    let case =
                        format!("on Instapaper: {library:03b}, spared: {spared:03b}, {account:?}");
                    let transaction = connection.transaction()?;
                    for id in (1..=3).filter(|id| !in_set(library, *id)) {
                        transaction
                            .execute("UPDATE tags SET remote_id = NULL WHERE id = ?1", [id])?;
                    }

                    // No tag has left an item yet: each one has its own, under
                    // the name of the server when it is there.
                    let mirrored = mirror_account(&transaction, &tags)?;
                    assert_eq!(mirrored.needs_complete_pull(), needed, "{case}");
                    for (id, own) in (1..).zip(NAMES) {
                        let name = name_of(id).filter(|_| in_set(library, id)).unwrap_or(own);
                        assert_eq!(names(&transaction, ItemId(id))?, [name], "{case}");
                        let stale = mirrored.stale.iter().any(|stale| stale.item == ItemId(id));
                        assert_eq!(stale, left(id), "{case}");
                    }

                    for stale in &mirrored.stale {
                        if !in_set(spared, stale.item.0) {
                            remove_from_item(&transaction, stale.item, stale.tag)?;
                        }
                    }
                    let before = stored(&transaction)?.len();
                    let deleted = mirrored.delete_unused(&transaction)?;

                    // Each name of the account is one tag, that of a remote tag
                    // with the name. The others are only in Lectern: those that
                    // never were elsewhere, and those that a spared item has.
                    let mut expected: Vec<(&str, bool)> =
                        account.iter().map(|tag| (tag.1, true)).collect();
                    for (id, own) in (1..).zip(NAMES) {
                        let here = !in_set(library, id) || in_set(spared, id);
                        if here && !account.iter().any(|tag| tag.1 == own) {
                            expected.push((own, false));
                        }
                    }
                    expected.push(("never pushed", false));
                    expected.sort_unstable();
                    expected.dedup();
                    let after = stored(&transaction)?;
                    let mut found = Vec::new();
                    for (_, remote_id, name) in &after {
                        if let Some(remote_id) = remote_id {
                            assert_eq!(name_of(*remote_id), Some(name.as_str()), "{case}");
                        }
                        found.push((name.as_str(), remote_id.is_some()));
                    }
                    found.sort_unstable();
                    assert_eq!(found, expected, "{case}");
                    assert_eq!(deleted, before - after.len(), "{case}");

                    // And the next pass finds nothing to do.
                    let (changes, last) = (transaction.total_changes(), last_id(&transaction)?);
                    let again = mirror_account(&transaction, &tags)?;
                    assert_eq!(again.stale, [], "{case}");
                    assert!(!again.needs_complete_pull(), "{case}");
                    assert_eq!(again.delete_unused(&transaction), Ok(0), "{case}");
                    assert_eq!(transaction.total_changes(), changes, "{case}");
                    assert_eq!(last_id(&transaction)?, last, "{case}");
                    assert_eq!(stored(&transaction)?, after, "{case}");
                }
            }
            Ok(())
        })
        .await
    }
}
