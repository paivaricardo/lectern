// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The folders of To Read: create, rename, delete, reorder and list in
//! order. Written by TAR-052.
//!
//! A folder lives only in Lectern, or on Instapaper too: then it has a remote
//! id, once Instapaper gave it one. The functions run inside
//! [`Library::call`], so that a caller can change a folder and queue the
//! action for Instapaper, or bring the folders and their bookmarks, in one
//! transaction. None of them opens one:
//!
//! ```
//! use lectern_core::library::connection::Library;
//! use lectern_core::library::types::{Folder, Residence};
//! use lectern_core::library::{folders, LibraryError};
//!
//! async fn create(library: &Library, title: String) -> Result<Folder, LibraryError> {
//!     library
//!         .call(move |connection| {
//!             let transaction = connection.transaction()?;
//!             let folder = folders::create(&transaction, &title, Residence::Instapaper)?;
//!             // Queue the action here, in the same transaction.
//!             transaction.commit()?;
//!             Ok(folder)
//!         })
//!         .await
//! }
//! ```
//!
//! [`Library::call`]: super::connection::Library::call

use std::collections::{BTreeMap, HashMap, HashSet};

use rusqlite::{params, Connection, OptionalExtension, Row, Transaction};

use super::types::{Folder, FolderId, Residence};
use super::LibraryError;
use crate::instapaper::types as remote;

// --- Reading ----------------------------------------------------------------

/// Every folder, in the user's order.
pub fn list(connection: &Connection) -> Result<Vec<Folder>, LibraryError> {
    let mut statement = connection.prepare(
        "SELECT id, residence, remote_id, title, position FROM folders ORDER BY position, id",
    )?;
    let folders = statement.query_map([], folder)?;
    Ok(folders.collect::<Result<_, _>>()?)
}

/// The folder `id`, or [`LibraryError::NotFound`].
pub fn get(connection: &Connection, id: FolderId) -> Result<Folder, LibraryError> {
    Ok(connection.query_row(
        "SELECT id, residence, remote_id, title, position FROM folders WHERE id = ?1",
        [id],
        folder,
    )?)
}

/// The folder that mirrors Instapaper's `remote_id`, if there is one: where
/// the pull puts a bookmark.
pub fn by_remote_id(
    connection: &Connection,
    remote_id: remote::FolderId,
) -> Result<Option<Folder>, LibraryError> {
    Ok(connection
        .query_row(
            "SELECT id, residence, remote_id, title, position FROM folders WHERE remote_id = ?1",
            [remote_id],
            folder,
        )
        .optional()?)
}

/// A row of `id, residence, remote_id, title, position`.
fn folder(row: &Row<'_>) -> rusqlite::Result<Folder> {
    Ok(Folder {
        id: row.get(0)?,
        residence: row.get(1)?,
        remote_id: row.get(2)?,
        title: row.get(3)?,
        position: row.get(4)?,
    })
}

// --- The user's changes -----------------------------------------------------

/// Creates a folder titled `title`, without the spaces around it, after all
/// the others. One that lives on Instapaper has no remote id until the outbox
/// pushes it and calls [`link`].
///
/// Fails with [`LibraryError::Duplicate`] when a folder has that title,
/// ignoring the case of ASCII letters, and with [`LibraryError::Statement`]
/// when the title is blank.
pub fn create(
    connection: &Connection,
    title: &str,
    residence: Residence,
) -> Result<Folder, LibraryError> {
    // The title is the only unique column written here, so `Duplicate` can
    // only mean the title. `RETURNING` is left out on purpose: `query_row`
    // stops at its row, before the statement ends, and `rusqlite` drops the
    // error of a commit that fails then.
    connection.execute(
        "INSERT INTO folders (title, residence, position)
         SELECT ?1, ?2, coalesce(max(position), 0) + 1 FROM folders",
        params![title.trim(), residence],
    )?;
    get(connection, FolderId(connection.last_insert_rowid()))
}

/// Titles the local folder `id` as `title`, without the spaces around it.
///
/// Fails with [`LibraryError::RemoteFolder`] when the folder lives on
/// Instapaper, whose API cannot rename one (DEC-052); otherwise as [`create`],
/// or with [`LibraryError::NotFound`].
pub fn rename(connection: &Connection, id: FolderId, title: &str) -> Result<(), LibraryError> {
    if get(connection, id)?.residence == Residence::Instapaper {
        return Err(LibraryError::RemoteFolder);
    }
    connection.execute(
        "UPDATE folders SET title = ?2 WHERE id = ?1",
        params![id, title.trim()],
    )?;
    Ok(())
}

/// Deletes the folder `id` and returns it, as its remote id is gone with it:
/// the outbox needs the id to delete the folder on Instapaper too.
///
/// Its items stay, outside any folder: back in Inbox, or still in the Archive
/// if they were in both. Fails with [`LibraryError::NotFound`].
pub fn delete(connection: &Connection, id: FolderId) -> Result<Folder, LibraryError> {
    let folder = get(connection, id)?;
    // The schema takes the items out of the folder (`ON DELETE SET NULL`). No
    // `RETURNING`, as in `create`.
    connection.execute("DELETE FROM folders WHERE id = ?1", [id])?;
    Ok(folder)
}

/// Puts back a folder that [`delete`] returned, as it was and with the id it
/// had: no other can have taken it, since the ids are never used again. Its
/// items stay where they are.
///
/// Its position may be another folder's by now: the caller puts the list in
/// order ([`reorder`]). Never writes over a folder: [`LibraryError::Duplicate`]
/// when one has the id, the title or the remote id.
pub fn restore(connection: &Connection, folder: &Folder) -> Result<(), LibraryError> {
    connection.execute(
        "INSERT INTO folders (id, residence, remote_id, title, position)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            folder.id,
            folder.residence,
            folder.remote_id,
            folder.title,
            folder.position
        ],
    )?;
    Ok(())
}

/// Puts the folders of `order` in that order.
///
/// The list may be older than the library, such as a screen drawn before a
/// pull, and still counts: a folder that is gone is skipped, as Instapaper
/// does, one named twice counts the first time, and a folder left out keeps
/// its place among the others.
///
/// Every folder is numbered again, also one left out, so that no two share a
/// position: the outbox sends those of every folder on Instapaper.
pub fn reorder(transaction: &Transaction<'_>, order: &[FolderId]) -> Result<(), LibraryError> {
    let folders: Vec<FolderId> = list(transaction)?.iter().map(|folder| folder.id).collect();
    let mut moved = HashSet::new();
    let order: Vec<FolderId> = order
        .iter()
        .copied()
        .filter(|id| folders.contains(id) && moved.insert(*id))
        .collect();
    // The places the moved folders had are theirs again, in the new order.
    let mut order = order.into_iter();
    let folders = folders.into_iter().filter_map(|id| {
        if moved.contains(&id) {
            order.next()
        } else {
            Some(id)
        }
    });
    let mut update =
        transaction.prepare("UPDATE folders SET position = ?2 WHERE id = ?1 AND position <> ?2")?;
    for (position, id) in (1_i64..).zip(folders) {
        update.execute(params![id, position])?;
    }
    Ok(())
}

// --- Instapaper's side ------------------------------------------------------

/// Gives the folder `id`, which lives on Instapaper, the remote id it got
/// when the outbox pushed it. With that id already, nothing changes.
///
/// Before the outbox creates the folder there, it reads it with [`get`]:
///
/// - A folder that is gone, is local or has a remote id needs no creating. In
///   the last case a pull linked it already, by its title ([`mirror`]).
/// - Otherwise the title to send is the one it has now, not the one it had
///   when the action was queued: [`mirror`] may have given it a number.
///
/// Fails, and changes nothing, with:
///
/// - [`LibraryError::NotFound`] when the folder was deleted during the push.
///   Instapaper has a folder nobody wants: the caller deletes it there.
/// - [`LibraryError::Duplicate`] when another folder has that remote id: the
///   pull brought it first, under another title. The two are one folder, so
///   the caller moves the items of `id` to the one [`by_remote_id`] finds,
///   replaces the local id in the outbox's data, and [`delete`]s `id` here,
///   without queueing that for Instapaper.
/// - [`LibraryError::Statement`] when the folder is local: the account changed
///   during the push, and the caller throws away the answer of the old one.
///   Also when the folder has another remote id: that is a bug.
pub fn link(
    connection: &Connection,
    id: FolderId,
    remote_id: remote::FolderId,
) -> Result<(), LibraryError> {
    match get(connection, id)?.remote_id {
        None => {}
        Some(linked) if linked == remote_id => return Ok(()),
        Some(_) => {
            tracing::warn!("a folder Instapaper has cannot take another remote id");
            return Err(LibraryError::Statement);
        }
    }
    connection.execute(
        "UPDATE folders SET remote_id = ?2 WHERE id = ?1",
        params![id, remote_id],
    )?;
    Ok(())
}

/// Makes the folder `id`, never pushed, live only in Lectern: for the outbox,
/// when Instapaper refuses for good to create it. Otherwise it would wait for
/// a push for ever, and [`rename`] would refuse it.
///
/// It keeps its title, its place and its local items; the items on Instapaper
/// leave it, as none goes into a local folder (DEC-052). A title the account
/// already has is refused too, but there the next [`mirror`] links the two
/// folders: so the outbox waits for one before it gives up, or those items
/// leave the folder for nothing.
///
/// Fails with [`LibraryError::NotFound`], and with
/// [`LibraryError::Statement`] when the folder has a remote id: a bug, as
/// Instapaper has it.
pub fn make_local(transaction: &Transaction<'_>, id: FolderId) -> Result<(), LibraryError> {
    if get(transaction, id)?.remote_id.is_some() {
        tracing::warn!("a folder Instapaper has cannot be made local");
        return Err(LibraryError::Statement);
    }
    leave(transaction, id)?;
    Ok(())
}

/// What [`mirror`] changed, in folders. A position that the caller then puts
/// back with [`reorder`] counts too.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Mirrored {
    pub added: usize,
    pub changed: usize,
    pub removed: usize,
    complete_pull: bool,
}

impl Mirrored {
    /// Whether an incremental pull would leave items out of their folders.
    ///
    /// It would when an item on Instapaper left a folder here, or when a
    /// folder that holds bookmarks there has just got its remote id here,
    /// being new or linked by its title. A folder that goes or comes changes
    /// none of its bookmarks, so no `since` sends them again.
    pub fn needs_complete_pull(&self) -> bool {
        self.complete_pull
    }
}

/// Makes the folders on Instapaper those of `remote`, the list the server has
/// (`GET /folders`), which wins. The same list again writes nothing.
///
/// - A folder is matched by its remote id, then by its title with one that
///   has no remote id: one the outbox has not pushed yet, or a local one,
///   which then lives on Instapaper too and keeps its items.
/// - A folder whose remote id is not in the list was deleted there: the items
///   on Instapaper leave it. It is deleted too, unless it still holds local
///   items: then it becomes local, with them.
/// - A title that two folders want, ignoring the case of ASCII letters as the
///   schema does, goes to the one on Instapaper with the lowest id, and each
///   of the others gets a number, as in "Work (2)": no title stops a pull.
/// - The positions are the server's, and folders at the same one keep the
///   order of the list.
///
/// The caller answers for four things:
///
/// - The list is whole and fresh. A folder it lacks is taken for deleted, so
///   a wrong empty list removes every folder.
/// - When [`Mirrored::needs_complete_pull`] says so, `sync_state.since` is
///   cleared in this same transaction. The pull is then complete, even if the
///   cycle is cut short and another one ends it, and puts the items in their
///   folders: also those of a folder that a wrong list took away.
/// - Nothing is pushed between fetching the list and this call: a folder
///   created there meanwhile is not in the list, and would be removed.
/// - On an error the transaction is rolled back: a commit would keep the
///   placeholder titles this writes halfway.
///
/// The outbox may hold what `remote` does not show yet:
///
/// - A folder whose deletion is waiting is left out of `remote`, or it would
///   come back.
/// - While a new order is waiting, the caller saves the ids of [`list`], calls
///   this, then [`reorder`] with the saved ids, all in one transaction. So a
///   folder this call has just linked keeps its place too.
pub fn mirror(
    transaction: &Transaction<'_>,
    remote: &[remote::Folder],
) -> Result<Mirrored, LibraryError> {
    let before = list(transaction)?;
    let mut wanted = wanted(remote);
    let mut complete_pull = false;
    for folder in &before {
        if folder.remote_id.is_some_and(|id| !wanted.contains_key(&id)) {
            complete_pull |= detach(transaction, folder)?;
        }
    }
    for (&id, folder) in &wanted {
        if by_remote_id(transaction, id)?.is_none() {
            complete_pull |= folder.holds;
            transaction.execute(
                "UPDATE folders SET residence = ?1, remote_id = ?2
                 WHERE title = ?3 AND remote_id IS NULL",
                params![Residence::Instapaper, id, folder.title],
            )?;
        }
    }

    let current = list(transaction)?;
    let mut others = current.clone();
    others.retain(|folder| folder.remote_id.is_none());
    number_repeated(
        wanted
            .values_mut()
            .map(|folder| &mut folder.title)
            .chain(others.iter_mut().map(|folder| &mut folder.title)),
    );
    // With each of these in place, the others keep their titles too: only a
    // folder that is new or changes its title can take one of theirs.
    let settled = wanted.iter().all(|(&id, wanted)| {
        current.iter().any(|folder| {
            folder.remote_id == Some(id)
                && folder.title == wanted.title
                && folder.position == wanted.position
        })
    });
    if settled {
        return Ok(Mirrored {
            complete_pull,
            ..difference(before, &current)
        });
    }

    // Two folders may have swapped titles, and each write must find its title
    // free: every folder lets go of its own first.
    transaction.execute("UPDATE folders SET title = hex(randomblob(16))", [])?;
    for (id, folder) in &wanted {
        transaction.execute(
            "INSERT INTO folders (residence, remote_id, title, position)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (remote_id) DO UPDATE
             SET title = excluded.title, position = excluded.position",
            params![Residence::Instapaper, id, folder.title, folder.position],
        )?;
    }
    for folder in &others {
        transaction.execute(
            "UPDATE folders SET title = ?2 WHERE id = ?1",
            params![folder.id, folder.title],
        )?;
    }
    Ok(Mirrored {
        complete_pull,
        ..difference(before, &list(transaction)?)
    })
}

/// What a folder on Instapaper is to be here.
struct Wanted {
    title: String,
    position: i64,
    /// Whether it holds bookmarks there.
    holds: bool,
}

/// What each folder of `remote` is to be here, by its id.
///
/// The title has no spaces around it, and is the id when it is blank, which
/// the schema refuses. Folders at the same position keep the order of
/// `remote`: each one goes right after the one before it.
fn wanted(remote: &[remote::Folder]) -> BTreeMap<remote::FolderId, Wanted> {
    let mut remote: Vec<&remote::Folder> = remote.iter().collect();
    remote.sort_by_key(|folder| folder.position);
    let mut wanted = BTreeMap::new();
    let mut free = i64::MIN;
    for folder in remote {
        if wanted.contains_key(&folder.id) {
            continue;
        }
        let title = match folder.title.trim() {
            "" => folder.id.0.to_string(),
            title => title.to_owned(),
        };
        let position = folder.position.max(free);
        free = position.saturating_add(1);
        wanted.insert(
            folder.id,
            Wanted {
                title,
                position,
                holds: folder.count > 0,
            },
        );
    }
    wanted
}

/// Puts a number after each title that an earlier one equals, ignoring the
/// case of ASCII letters.
fn number_repeated<'a>(titles: impl Iterator<Item = &'a mut String>) {
    let mut taken = HashSet::new();
    let repeated: Vec<&mut String> = titles
        .filter(|title| !taken.insert(title.to_ascii_lowercase()))
        .collect();
    for title in repeated {
        let mut number = 2;
        let mut numbered = format!("{title} ({number})");
        while !taken.insert(numbered.to_ascii_lowercase()) {
            number += 1;
            numbered = format!("{title} ({number})");
        }
        *title = numbered;
    }
}

/// How many folders changed from `before` to `after`.
fn difference(before: Vec<Folder>, after: &[Folder]) -> Mirrored {
    let mut before: HashMap<FolderId, Folder> = before
        .into_iter()
        .map(|folder| (folder.id, folder))
        .collect();
    let mut mirrored = Mirrored::default();
    for folder in after {
        match before.remove(&folder.id) {
            None => mirrored.added += 1,
            Some(old) if old != *folder => mirrored.changed += 1,
            Some(_) => {}
        }
    }
    mirrored.removed = before.len();
    mirrored
}

/// Takes every folder off Instapaper, for a change of account (DEC-053).
///
/// One that Instapaper has is deleted when no item is left in it; if it still
/// holds local items, it becomes local, with them. One not pushed yet exists
/// only in Lectern, so it becomes local even when it is empty.
///
/// The caller first deletes the items of the account that leaves, and makes
/// local the ones that stay: an item still on Instapaper leaves its folder.
pub fn detach_all(transaction: &Transaction<'_>) -> Result<(), LibraryError> {
    for folder in list(transaction)? {
        if folder.residence == Residence::Instapaper {
            detach(transaction, &folder)?;
        }
    }
    Ok(())
}

/// Takes a folder off Instapaper, as [`detach_all`] says, and tells whether an
/// item on Instapaper left it.
fn detach(transaction: &Transaction<'_>, folder: &Folder) -> Result<bool, LibraryError> {
    let left = leave(transaction, folder.id)?;
    if folder.remote_id.is_some() {
        transaction.execute(
            "DELETE FROM folders
             WHERE id = ?1 AND NOT EXISTS (SELECT 1 FROM items WHERE folder_id = ?1)",
            [folder.id],
        )?;
    }
    Ok(left)
}

/// Makes the folder `id` local, without the items on Instapaper, and tells
/// whether there was any.
fn leave(transaction: &Transaction<'_>, id: FolderId) -> Result<bool, LibraryError> {
    let left = transaction.execute(
        "UPDATE items SET folder_id = NULL WHERE folder_id = ?1 AND residence = ?2",
        params![id, Residence::Instapaper],
    )?;
    transaction.execute(
        "UPDATE folders SET residence = ?2, remote_id = NULL WHERE id = ?1",
        params![id, Residence::Local],
    )?;
    Ok(left > 0)
}

#[cfg(test)]
mod tests {
    use std::error::Error;

    use super::Residence::{Instapaper, Local};
    use super::*;
    use crate::instapaper::fake::FakeInstapaper;
    use crate::instapaper::FoldersApi;
    use crate::library::connection::Library;
    use crate::library::types::ItemId;

    type TestResult = Result<(), Box<dyn Error>>;

    /// An item, its folder, and whether it is archived.
    type Place = (ItemId, Option<FolderId>, bool);

    /// A library in memory, and the functions of this module run through
    /// [`Library::call`], as the rest of the core runs them.
    struct Folders(Library);

    impl Folders {
        async fn open() -> Result<Self, LibraryError> {
            Library::open_in_memory().await.map(Self)
        }

        async fn list(&self) -> Result<Vec<Folder>, LibraryError> {
            self.0.call(|connection| list(connection)).await
        }

        async fn titles(&self) -> Result<Vec<String>, LibraryError> {
            let folders = self.list().await?;
            Ok(folders.into_iter().map(|folder| folder.title).collect())
        }

        async fn get(&self, id: FolderId) -> Result<Folder, LibraryError> {
            self.0.call(move |connection| get(connection, id)).await
        }

        async fn create(
            &self,
            title: &'static str,
            residence: Residence,
        ) -> Result<Folder, LibraryError> {
            self.0
                .call(move |connection| create(connection, title, residence))
                .await
        }

        async fn rename(&self, id: FolderId, title: &'static str) -> Result<(), LibraryError> {
            self.0
                .call(move |connection| rename(connection, id, title))
                .await
        }

        async fn delete(&self, id: FolderId) -> Result<Folder, LibraryError> {
            self.0.call(move |connection| delete(connection, id)).await
        }

        async fn restore(&self, folder: Folder) -> Result<(), LibraryError> {
            self.0
                .call(move |connection| restore(connection, &folder))
                .await
        }

        async fn reorder(&self, order: Vec<FolderId>) -> Result<(), LibraryError> {
            self.0
                .call(move |connection| {
                    let transaction = connection.transaction()?;
                    reorder(&transaction, &order)?;
                    Ok(transaction.commit()?)
                })
                .await
        }

        async fn by_remote_id(&self, remote_id: i64) -> Result<Option<Folder>, LibraryError> {
            let remote_id = remote::FolderId(remote_id);
            self.0
                .call(move |connection| by_remote_id(connection, remote_id))
                .await
        }

        async fn link(&self, id: FolderId, remote_id: i64) -> Result<(), LibraryError> {
            let remote_id = remote::FolderId(remote_id);
            self.0
                .call(move |connection| link(connection, id, remote_id))
                .await
        }

        async fn mirror(&self, remote: Vec<remote::Folder>) -> Result<Mirrored, LibraryError> {
            self.0
                .call(move |connection| {
                    let transaction = connection.transaction()?;
                    let mirrored = mirror(&transaction, &remote)?;
                    transaction.commit()?;
                    Ok(mirrored)
                })
                .await
        }

        /// How many rows the library has ever written.
        async fn writes(&self) -> Result<u64, LibraryError> {
            self.0
                .call(|connection| Ok(connection.total_changes()))
                .await
        }

        async fn make_local(&self, id: FolderId) -> Result<(), LibraryError> {
            self.0
                .call(move |connection| {
                    let transaction = connection.transaction()?;
                    make_local(&transaction, id)?;
                    Ok(transaction.commit()?)
                })
                .await
        }

        async fn detach_all(&self) -> Result<(), LibraryError> {
            self.0
                .call(|connection| {
                    let transaction = connection.transaction()?;
                    detach_all(&transaction)?;
                    Ok(transaction.commit()?)
                })
                .await
        }

        /// Puts an item in the folder, by plain SQL: the items are TAR-050's.
        async fn add_item(
            &self,
            folder: FolderId,
            residence: Residence,
            archived: bool,
        ) -> Result<ItemId, LibraryError> {
            self.0
                .call(move |connection| {
                    Ok(connection.query_row(
                        "INSERT INTO items (origin, residence, folder_id, archived, saved_at)
                         VALUES ('url', ?1, ?2, ?3, 0) RETURNING id",
                        params![residence, folder, archived],
                        |row| row.get(0),
                    )?)
                })
                .await
        }

        /// Where each item is.
        async fn items(&self) -> Result<Vec<Place>, LibraryError> {
            self.0
                .call(|connection| {
                    let mut statement = connection
                        .prepare("SELECT id, folder_id, archived FROM items ORDER BY id")?;
                    let items = statement
                        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
                    Ok(items.collect::<Result<_, _>>()?)
                })
                .await
        }
    }

    // --- Creating and listing ------------------------------------------------

    #[tokio::test]
    async fn a_new_folder_lives_where_it_is_told_and_goes_last() -> TestResult {
        let folders = Folders::open().await?;
        assert_eq!(folders.list().await?, []);
        let work = folders.create("Work", Local).await?;
        let home = folders.create("Home", Instapaper).await?;
        assert_eq!((work.residence, work.title.as_str()), (Local, "Work"));
        assert_eq!((home.residence, home.title.as_str()), (Instapaper, "Home"));
        assert_eq!((work.remote_id, home.remote_id), (None, None));
        assert!(work.position < home.position);
        assert_eq!(folders.list().await?, [work.clone(), home]);
        assert_eq!(folders.get(work.id).await?, work);
        Ok(())
    }

    #[tokio::test]
    async fn the_list_follows_the_positions() -> TestResult {
        let folders = Folders::open().await?;
        folders
            .0
            .call(|connection| {
                Ok(connection.execute_batch(
                    "INSERT INTO folders (residence, title, position)
                     VALUES ('local', 'Third', 30), ('instapaper', 'First', -5),
                            ('local', 'Second', 7), ('instapaper', 'Fourth', 30)",
                )?)
            })
            .await?;
        assert_eq!(
            folders.titles().await?,
            ["First", "Second", "Third", "Fourth"]
        );
        folders.create("Last", Local).await?;
        assert_eq!(
            folders.titles().await?,
            ["First", "Second", "Third", "Fourth", "Last"]
        );
        Ok(())
    }

    #[tokio::test]
    async fn a_taken_title_is_a_duplicate_whatever_its_case_or_spaces() -> TestResult {
        let folders = Folders::open().await?;
        let work = folders.create(" Work\n", Local).await?;
        assert_eq!(work.title, "Work");
        for title in ["Work", "wORK", "  work "] {
            for residence in [Local, Instapaper] {
                assert_eq!(
                    folders.create(title, residence).await,
                    Err(LibraryError::Duplicate)
                );
            }
        }
        assert_eq!(folders.list().await?, [work]);
        Ok(())
    }

    #[tokio::test]
    async fn a_blank_title_creates_nothing() -> TestResult {
        let folders = Folders::open().await?;
        for title in ["", " \t\n"] {
            assert_eq!(
                folders.create(title, Local).await,
                Err(LibraryError::Statement)
            );
        }
        assert_eq!(folders.list().await?, []);
        Ok(())
    }

    #[tokio::test]
    async fn an_unknown_folder_is_not_found() -> TestResult {
        let folders = Folders::open().await?;
        assert_eq!(folders.get(FolderId(7)).await, Err(LibraryError::NotFound));
        Ok(())
    }

    // --- Renaming ------------------------------------------------------------

    #[tokio::test]
    async fn a_local_folder_is_renamed_in_its_place() -> TestResult {
        let folders = Folders::open().await?;
        let work = folders.create("Work", Local).await?;
        let home = folders.create("Home", Local).await?;
        folders.rename(work.id, " Job ").await?;
        let job = Folder {
            title: "Job".to_owned(),
            ..work
        };
        assert_eq!(folders.list().await?, [job, home]);
        Ok(())
    }

    #[tokio::test]
    async fn a_title_can_change_only_its_case() -> TestResult {
        let folders = Folders::open().await?;
        let work = folders.create("work", Local).await?;
        folders.rename(work.id, "Work").await?;
        assert_eq!(folders.titles().await?, ["Work"]);
        Ok(())
    }

    #[tokio::test]
    async fn a_folder_on_instapaper_is_not_renamed_even_before_its_push() -> TestResult {
        let folders = Folders::open().await?;
        let work = folders.create("Work", Instapaper).await?;
        let refused = Err(LibraryError::RemoteFolder);
        assert_eq!(folders.rename(work.id, "Job").await, refused);
        folders.link(work.id, 70).await?;
        assert_eq!(folders.rename(work.id, "Job").await, refused);
        assert_eq!(folders.titles().await?, ["Work"]);
        Ok(())
    }

    #[tokio::test]
    async fn a_rename_that_cannot_be_changes_nothing() -> TestResult {
        let folders = Folders::open().await?;
        folders.create("Work", Instapaper).await?;
        let home = folders.create("Home", Local).await?;
        let cases = [
            (home.id, "wORK ", LibraryError::Duplicate),
            (home.id, "  ", LibraryError::Statement),
            (FolderId(99), "Job", LibraryError::NotFound),
        ];
        for (id, title, error) in cases {
            assert_eq!(folders.rename(id, title).await, Err(error));
        }
        assert_eq!(folders.titles().await?, ["Work", "Home"]);
        Ok(())
    }

    // --- Deleting ------------------------------------------------------------

    #[tokio::test]
    async fn a_deleted_folder_leaves_its_items_and_the_archive_as_it_was() -> TestResult {
        let folders = Folders::open().await?;
        let work = folders.create("Work", Instapaper).await?;
        let home = folders.create("Home", Local).await?;
        let to_read = folders.add_item(work.id, Instapaper, false).await?;
        let archived = folders.add_item(work.id, Instapaper, true).await?;
        let local = folders.add_item(work.id, Local, false).await?;
        let other = folders.add_item(home.id, Local, true).await?;
        folders.delete(work.id).await?;
        assert_eq!(
            folders.items().await?,
            [
                (to_read, None, false),
                (archived, None, true),
                (local, None, false),
                (other, Some(home.id), true),
            ]
        );
        assert_eq!(folders.list().await?, [home]);
        Ok(())
    }

    #[tokio::test]
    async fn a_deleted_folder_comes_back_with_its_remote_id() -> TestResult {
        let folders = Folders::open().await?;
        let work = folders.create("Work", Instapaper).await?;
        folders.link(work.id, 70).await?;
        let linked = folders.get(work.id).await?;
        assert_eq!(folders.delete(work.id).await?, linked);
        // Deleted for good, with its title free again.
        assert_eq!(folders.delete(work.id).await, Err(LibraryError::NotFound));
        assert_ne!(folders.create("Work", Local).await?.id, work.id);
        Ok(())
    }

    #[tokio::test]
    async fn a_deletion_keeps_the_order_and_a_new_folder_still_goes_last() -> TestResult {
        let folders = Folders::open().await?;
        for title in ["First", "Second", "Third"] {
            folders.create(title, Local).await?;
        }
        let before = folders.list().await?;
        folders.delete(before[1].id).await?;
        assert_eq!(
            folders.list().await?,
            [before[0].clone(), before[2].clone()]
        );
        folders.delete(before[0].id).await?;
        folders.create("Fourth", Local).await?;
        assert_eq!(folders.titles().await?, ["Third", "Fourth"]);
        Ok(())
    }

    // --- Restoring -----------------------------------------------------------

    #[tokio::test]
    async fn a_restored_folder_is_the_one_that_was_deleted() -> TestResult {
        let folders = Folders::open().await?;
        folders.create("First", Local).await?;
        let work = folders.create("Work", Instapaper).await?;
        folders.link(work.id, 70).await?;
        folders.create("Last", Instapaper).await?;
        let linked = folders.get(work.id).await?;
        let item = folders.add_item(work.id, Instapaper, false).await?;

        folders.delete(work.id).await?;
        folders.restore(linked.clone()).await?;
        assert_eq!(folders.get(work.id).await?, linked);
        assert_eq!(folders.titles().await?, ["First", "Work", "Last"]);
        // Its items do not come back with it: they are the caller's.
        assert_eq!(folders.items().await?, [(item, None, false)]);

        let local = folders.create("Home", Local).await?;
        folders.delete(local.id).await?;
        folders.restore(local.clone()).await?;
        assert_eq!(folders.get(local.id).await?, local);
        Ok(())
    }

    #[tokio::test]
    async fn the_id_of_a_deleted_folder_is_never_taken_by_another() -> TestResult {
        let folders = Folders::open().await?;
        let work = folders.create("Work", Instapaper).await?;
        folders.delete(work.id).await?;
        let home = folders.create("Home", Local).await?;
        assert_ne!(home.id, work.id);

        folders.restore(work.clone()).await?;
        assert_eq!(folders.get(work.id).await?, work);
        assert_eq!(folders.get(home.id).await?, home);
        Ok(())
    }

    #[tokio::test]
    async fn a_restore_never_writes_over_a_folder() -> TestResult {
        let folders = Folders::open().await?;
        let work = folders.create("Work", Instapaper).await?;
        folders.link(work.id, 70).await?;
        let work = folders.get(work.id).await?;
        let home = folders.create("Home", Instapaper).await?;
        folders.add_item(work.id, Instapaper, false).await?;
        let before = (folders.list().await?, folders.items().await?);

        let cases = [
            // The id, with another title.
            Folder {
                title: "Another".to_owned(),
                ..work.clone()
            },
            // The title, in another case, with another id.
            Folder {
                id: FolderId(99),
                title: "wORK".to_owned(),
                remote_id: None,
                ..work.clone()
            },
            // The remote id.
            Folder {
                id: FolderId(99),
                title: "Elsewhere".to_owned(),
                ..work.clone()
            },
            Folder {
                id: home.id,
                ..work
            },
        ];
        for folder in cases {
            assert_eq!(folders.restore(folder).await, Err(LibraryError::Duplicate));
            assert_eq!((folders.list().await?, folders.items().await?), before);
        }
        Ok(())
    }

    #[tokio::test]
    async fn a_restored_folder_keeps_its_number_even_if_another_has_it_now() -> TestResult {
        let (folders, ids) = four().await?;
        let second = folders.get(ids[1]).await?;
        folders.delete(ids[1]).await?;
        folders.restore(second.clone()).await?;
        assert_eq!(folders.titles().await?, ["A", "B", "C", "D"]);

        // A reorder numbers the others again, and one of them has its number.
        folders.delete(ids[1]).await?;
        folders.reorder(vec![ids[3], ids[2], ids[0]]).await?;
        folders.restore(second.clone()).await?;
        assert_eq!(folders.get(ids[1]).await?.position, second.position);
        assert_eq!(folders.get(ids[2]).await?.position, second.position);
        assert_eq!(folders.titles().await?, ["D", "B", "C", "A"]);
        Ok(())
    }

    // --- Reordering ----------------------------------------------------------

    /// Four folders, "A" to "D", and their ids.
    async fn four() -> Result<(Folders, [FolderId; 4]), LibraryError> {
        let folders = Folders::open().await?;
        let ids = [
            folders.create("A", Local).await?.id,
            folders.create("B", Instapaper).await?.id,
            folders.create("C", Local).await?.id,
            folders.create("D", Instapaper).await?.id,
        ];
        Ok((folders, ids))
    }

    #[tokio::test]
    async fn the_folders_take_the_new_order() -> TestResult {
        let (folders, [a, b, c, d]) = four().await?;
        folders.reorder(vec![c, a, d, b]).await?;
        assert_eq!(folders.titles().await?, ["C", "A", "D", "B"]);
        folders.create("E", Local).await?;
        assert_eq!(folders.titles().await?, ["C", "A", "D", "B", "E"]);
        Ok(())
    }

    #[tokio::test]
    async fn a_folder_left_out_of_the_order_keeps_its_place() -> TestResult {
        let (folders, [a, _, _, d]) = four().await?;
        folders.reorder(vec![d, a]).await?;
        assert_eq!(folders.titles().await?, ["D", "B", "C", "A"]);
        folders.reorder(Vec::new()).await?;
        assert_eq!(folders.titles().await?, ["D", "B", "C", "A"]);
        Ok(())
    }

    #[tokio::test]
    async fn an_unknown_or_repeated_folder_does_not_spoil_the_order() -> TestResult {
        let (folders, [a, b, c, d]) = four().await?;
        folders.delete(b).await?;
        folders.reorder(vec![d, b, c, d, FolderId(99), a]).await?;
        assert_eq!(folders.titles().await?, ["D", "C", "A"]);
        Ok(())
    }

    #[tokio::test]
    async fn folders_that_shared_a_position_no_longer_do() -> TestResult {
        let (folders, [a, b, _, _]) = four().await?;
        folders
            .0
            .call(|connection| Ok(connection.execute("UPDATE folders SET position = 5", [])?))
            .await?;
        folders.reorder(vec![b, a]).await?;
        let positions: Vec<(String, i64)> = folders
            .list()
            .await?
            .into_iter()
            .map(|folder| (folder.title, folder.position))
            .collect();
        let expected = [("B", 1), ("A", 2), ("C", 3), ("D", 4)];
        assert_eq!(
            positions,
            expected.map(|(title, position)| (title.to_owned(), position))
        );
        Ok(())
    }

    // --- Failing to save -----------------------------------------------------

    /// Outside a transaction, a statement commits as it ends, and only then
    /// can a full disk refuse it. A test cannot fill the disk, so a trigger
    /// breaks a deferred foreign key, which the same commit checks.
    #[tokio::test]
    async fn a_change_that_was_not_saved_is_an_error() -> TestResult {
        let folders = Folders::open().await?;
        let work = folders.create("Work", Local).await?;
        folders
            .0
            .call(|connection| {
                Ok(connection.execute_batch(
                    "CREATE TABLE refused (
                         item_id INTEGER REFERENCES items (id) DEFERRABLE INITIALLY DEFERRED
                     );
                     CREATE TRIGGER refuse_insert AFTER INSERT ON folders BEGIN
                         INSERT INTO refused (item_id) VALUES (99);
                     END;
                     CREATE TRIGGER refuse_delete AFTER DELETE ON folders BEGIN
                         INSERT INTO refused (item_id) VALUES (99);
                     END;",
                )?)
            })
            .await?;
        assert!(folders.create("Home", Local).await.is_err());
        assert!(folders.delete(work.id).await.is_err());
        assert_eq!(folders.list().await?, [work]);
        Ok(())
    }

    // --- The remote id -------------------------------------------------------

    #[tokio::test]
    async fn a_linked_folder_is_found_by_its_remote_id() -> TestResult {
        let folders = Folders::open().await?;
        let work = folders.create("Work", Instapaper).await?;
        folders.create("Home", Instapaper).await?;
        assert_eq!(folders.by_remote_id(70).await?, None);
        folders.link(work.id, 70).await?;
        let linked = Folder {
            remote_id: Some(remote::FolderId(70)),
            ..work
        };
        assert_eq!(folders.by_remote_id(70).await?, Some(linked.clone()));
        // The pull may have linked it first: there is nothing to write.
        let writes = folders.writes().await?;
        folders.link(linked.id, 70).await?;
        assert_eq!(folders.writes().await?, writes);
        assert_eq!(folders.get(linked.id).await?, linked);
        Ok(())
    }

    #[tokio::test]
    async fn a_link_that_cannot_be_changes_nothing() -> TestResult {
        let folders = Folders::open().await?;
        let work = folders.create("Work", Instapaper).await?;
        let home = folders.create("Home", Instapaper).await?;
        let local = folders.create("Local", Local).await?;
        folders.link(work.id, 70).await?;
        let before = folders.list().await?;
        let cases = [
            (home.id, 70, LibraryError::Duplicate),
            (FolderId(99), 71, LibraryError::NotFound),
            (local.id, 71, LibraryError::Statement),
            (work.id, 71, LibraryError::Statement),
        ];
        for (id, remote_id, error) in cases {
            assert_eq!(folders.link(id, remote_id).await, Err(error));
        }
        assert_eq!(folders.list().await?, before);
        Ok(())
    }

    // --- Mirroring Instapaper ------------------------------------------------

    /// A folder on Instapaper.
    fn on_instapaper(id: i64, title: &str, position: i64) -> remote::Folder {
        remote::Folder {
            id: remote::FolderId(id),
            title: title.to_owned(),
            slug: String::new(),
            position,
            public: false,
            count: 0,
        }
    }

    /// What [`mirror`] answers when it asks for no complete pull.
    fn mirrored(added: usize, changed: usize, removed: usize) -> Mirrored {
        Mirrored {
            added,
            changed,
            removed,
            complete_pull: false,
        }
    }

    #[tokio::test]
    async fn the_folders_of_instapaper_arrive_once() -> TestResult {
        let folders = Folders::open().await?;
        let local = folders.create("Local", Local).await?;
        let remote = vec![on_instapaper(70, "Home", 9), on_instapaper(71, " Work ", 4)];
        assert_eq!(folders.mirror(remote.clone()).await?, mirrored(2, 0, 0));
        let list = folders.list().await?;
        assert_eq!(folders.titles().await?, ["Local", "Work", "Home"]);
        assert_eq!(list[0], local);
        let work = &list[1];
        assert_eq!(
            (work.residence, work.remote_id, work.position),
            (Instapaper, Some(remote::FolderId(71)), 4)
        );
        assert_eq!(folders.mirror(remote).await?, Mirrored::default());
        assert_eq!(folders.list().await?, list);
        Ok(())
    }

    #[tokio::test]
    async fn the_same_list_again_writes_nothing() -> TestResult {
        let folders = Folders::open().await?;
        folders.create("Home", Local).await?;
        folders.create("Waiting", Instapaper).await?;
        // A title the local folder gives up, a repeated and a blank one, and
        // two folders at the same position.
        folders.mirror(vec![on_instapaper(70, "Job", 5)]).await?;
        let remote = vec![
            on_instapaper(70, "Home", 5),
            on_instapaper(72, "Work", 8),
            on_instapaper(71, "work", 8),
            on_instapaper(73, " ", 9),
        ];
        folders.mirror(remote.clone()).await?;
        let list = folders.list().await?;
        assert_eq!(list.len(), 6);
        let writes = folders.writes().await?;
        assert_eq!(folders.mirror(remote).await?, Mirrored::default());
        assert_eq!(folders.writes().await?, writes);
        assert_eq!(folders.list().await?, list);
        Ok(())
    }

    #[tokio::test]
    async fn folders_at_the_same_position_keep_the_order_of_the_list() -> TestResult {
        let folders = Folders::open().await?;
        let [a, b, c] =
            [(70, "A"), (71, "B"), (72, "C")].map(|(id, title)| on_instapaper(id, title, 0));
        let next = on_instapaper(69, "Next", 1);
        for (remote, titles) in [
            ([&c, &next, &a, &b], ["C", "A", "B", "Next"]),
            ([&b, &a, &c, &next], ["B", "A", "C", "Next"]),
        ] {
            let remote: Vec<remote::Folder> = remote.into_iter().cloned().collect();
            folders.mirror(remote.clone()).await?;
            assert_eq!(folders.titles().await?, titles);
            assert_eq!(folders.mirror(remote).await?, Mirrored::default());
        }
        Ok(())
    }

    #[tokio::test]
    async fn a_folder_renamed_and_moved_there_keeps_its_items() -> TestResult {
        let folders = Folders::open().await?;
        folders
            .mirror(vec![
                on_instapaper(70, "Work", 1),
                on_instapaper(71, "Home", 2),
            ])
            .await?;
        let before = folders.list().await?;
        let item = folders.add_item(before[0].id, Instapaper, false).await?;
        let remote = vec![on_instapaper(70, "Job", 3), on_instapaper(71, "Home", 2)];
        assert_eq!(folders.mirror(remote).await?, mirrored(0, 1, 0));
        let job = Folder {
            title: "Job".to_owned(),
            position: 3,
            ..before[0].clone()
        };
        assert_eq!(folders.list().await?, [before[1].clone(), job]);
        assert_eq!(folders.items().await?, [(item, Some(before[0].id), false)]);
        Ok(())
    }

    #[tokio::test]
    async fn folders_can_swap_titles() -> TestResult {
        let folders = Folders::open().await?;
        let remote = |titles: [&str; 3]| {
            vec![
                on_instapaper(70, titles[0], 1),
                on_instapaper(71, titles[1], 2),
                on_instapaper(72, titles[2], 3),
            ]
        };
        folders.mirror(remote(["A", "B", "C"])).await?;
        let ids: Vec<FolderId> = folders.list().await?.iter().map(|f| f.id).collect();
        for titles in [["b", "A", "C"], ["C", "B", "a"], ["A", "C", "B"]] {
            folders.mirror(remote(titles)).await?;
            let list = folders.list().await?;
            assert_eq!(list.iter().map(|f| f.id).collect::<Vec<_>>(), ids);
            assert_eq!(folders.titles().await?, titles);
        }
        // And their places with them.
        let mut swapped = remote(["C", "A", "B"]);
        swapped[0].position = 2;
        swapped[1].position = 1;
        assert_eq!(folders.mirror(swapped).await?, mirrored(0, 2, 0));
        assert_eq!(folders.titles().await?, ["A", "C", "B"]);
        assert_eq!(folders.get(ids[0]).await?.title, "C");
        Ok(())
    }

    #[tokio::test]
    async fn a_folder_waiting_for_its_push_is_the_one_with_its_title() -> TestResult {
        let folders = Folders::open().await?;
        let waiting = folders.create("Work", Instapaper).await?;
        folders.create("Home", Instapaper).await?;
        let remote = vec![on_instapaper(70, "Work", 8)];
        assert_eq!(folders.mirror(remote).await?, mirrored(0, 1, 0));
        let work = Folder {
            remote_id: Some(remote::FolderId(70)),
            position: 8,
            ..waiting
        };
        assert_eq!(folders.get(work.id).await?, work);
        // The other one still waits, though Instapaper does not list it.
        assert_eq!(folders.titles().await?, ["Home", "Work"]);
        Ok(())
    }

    #[tokio::test]
    async fn a_local_folder_becomes_the_one_with_its_title_and_keeps_its_items() -> TestResult {
        let folders = Folders::open().await?;
        let local = folders.create("WORK", Local).await?;
        let item = folders.add_item(local.id, Local, true).await?;
        // Two folders there have that title: the older one takes it.
        let remote = vec![on_instapaper(71, "work", 1), on_instapaper(70, "Work", 2)];
        assert_eq!(folders.mirror(remote.clone()).await?, mirrored(1, 1, 0));
        let work = Folder {
            id: local.id,
            residence: Instapaper,
            remote_id: Some(remote::FolderId(70)),
            title: "Work".to_owned(),
            position: 2,
        };
        assert_eq!(folders.get(local.id).await?, work);
        assert_eq!(folders.titles().await?, ["work (2)", "Work"]);
        assert_eq!(folders.items().await?, [(item, Some(local.id), true)]);
        assert_eq!(folders.mirror(remote).await?, Mirrored::default());
        Ok(())
    }

    #[tokio::test]
    async fn spaces_around_a_title_there_do_not_make_another_folder() -> TestResult {
        let folders = Folders::open().await?;
        let work = folders.create("Work", Local).await?.id;
        let remote = vec![on_instapaper(70, " Work ", 1)];
        assert_eq!(folders.mirror(remote).await?, mirrored(0, 1, 0));
        assert_eq!(folders.titles().await?, ["Work"]);
        assert_eq!(
            folders.get(work).await?.remote_id,
            Some(remote::FolderId(70))
        );
        Ok(())
    }

    #[tokio::test]
    async fn a_folder_that_only_moved_there_counts_as_changed() -> TestResult {
        let folders = Folders::open().await?;
        let [work, home] = [on_instapaper(70, "Work", 1), on_instapaper(71, "Home", 2)];
        folders.mirror(vec![work.clone(), home.clone()]).await?;
        let moved = on_instapaper(70, "Work", 3);
        assert_eq!(folders.mirror(vec![home, moved]).await?, mirrored(0, 1, 0));
        assert_eq!(folders.titles().await?, ["Home", "Work"]);
        Ok(())
    }

    #[tokio::test]
    async fn a_folder_renamed_there_to_the_title_of_one_here_leaves_both() -> TestResult {
        for residence in [Local, Instapaper] {
            let folders = Folders::open().await?;
            folders.mirror(vec![on_instapaper(70, "Job", 1)]).await?;
            let job = folders.list().await?[0].id;
            let here = folders.create("Work", residence).await?.id;
            let there = folders.add_item(job, Instapaper, false).await?;
            let item = folders.add_item(here, residence, false).await?;

            let remote = vec![on_instapaper(70, "work", 1)];
            assert_eq!(folders.mirror(remote.clone()).await?, mirrored(0, 2, 0));
            assert_eq!(folders.titles().await?, ["work", "Work (2)"]);
            let moved = folders.get(here).await?;
            assert_eq!((moved.residence, moved.remote_id), (residence, None));
            assert_eq!(
                folders.items().await?,
                [(there, Some(job), false), (item, Some(here), false)]
            );
            assert_eq!(folders.mirror(remote).await?, Mirrored::default());
        }
        Ok(())
    }

    #[tokio::test]
    async fn folders_whose_titles_differ_only_by_case_all_arrive() -> TestResult {
        let folders = Folders::open().await?;
        folders.create("Work (2)", Local).await?;
        let server = FakeInstapaper::new();
        let oldest = server.add_raw_folder("Work");
        for title in ["WORK", "work", "Ação", "AÇÃO"] {
            server.add_raw_folder(title);
        }
        assert_eq!(folders.mirror(server.folders()).await?, mirrored(5, 0, 0));
        // SQLite tells the accented letters' cases apart, and so does this.
        assert_eq!(
            folders.titles().await?,
            ["Work (2)", "Work", "WORK (3)", "work (4)", "Ação", "AÇÃO"]
        );
        assert_eq!(folders.mirror(server.folders()).await?, Mirrored::default());
        // With the oldest gone, the next one has its title to itself.
        server.delete_folder(oldest).await?;
        assert_eq!(folders.mirror(server.folders()).await?, mirrored(0, 2, 1));
        assert_eq!(
            folders.titles().await?,
            ["Work (2)", "WORK", "work (3)", "Ação", "AÇÃO"]
        );
        Ok(())
    }

    #[tokio::test]
    async fn a_folder_deleted_there_gives_back_the_items_of_instapaper() -> TestResult {
        let folders = Folders::open().await?;
        folders
            .mirror(vec![
                on_instapaper(70, "Work", 1),
                on_instapaper(71, "Home", 2),
            ])
            .await?;
        let list = folders.list().await?;
        let (work, home) = (list[0].id, list[1].id);
        let synced = folders.add_item(work, Instapaper, false).await?;
        let archived = folders.add_item(work, Instapaper, true).await?;
        let local = folders.add_item(home, Local, false).await?;
        let mixed = folders.add_item(home, Instapaper, false).await?;

        let deleted = Mirrored {
            complete_pull: true,
            ..mirrored(0, 1, 1)
        };
        assert_eq!(folders.mirror(Vec::new()).await?, deleted);
        let list = folders.list().await?;
        assert_eq!(folders.titles().await?, ["Home"]);
        assert_eq!((list[0].residence, list[0].remote_id), (Local, None));
        assert_eq!(
            folders.items().await?,
            [
                (synced, None, false),
                (archived, None, true),
                (local, Some(home), false),
                (mixed, None, false),
            ]
        );
        Ok(())
    }

    #[tokio::test]
    async fn a_folder_deleted_and_made_again_there_keeps_its_local_items() -> TestResult {
        let folders = Folders::open().await?;
        folders.mirror(vec![on_instapaper(70, "Work", 1)]).await?;
        let work = folders.list().await?[0].id;
        let local = folders.add_item(work, Local, false).await?;
        let synced = folders.add_item(work, Instapaper, false).await?;
        let again = vec![on_instapaper(90, "Work", 1)];
        let linked = Mirrored {
            complete_pull: true,
            ..mirrored(0, 1, 0)
        };
        assert_eq!(folders.mirror(again).await?, linked);
        assert_eq!(
            folders.get(work).await?.remote_id,
            Some(remote::FolderId(90))
        );
        assert_eq!(
            folders.items().await?,
            [(local, Some(work), false), (synced, None, false)]
        );
        Ok(())
    }

    #[tokio::test]
    async fn a_strange_list_does_not_stop_the_pull() -> TestResult {
        let folders = Folders::open().await?;
        let remote = vec![
            on_instapaper(70, " ", 1),
            on_instapaper(71, "", 2),
            on_instapaper(72, "Work", 3),
            on_instapaper(72, "Work", 3),
        ];
        assert_eq!(folders.mirror(remote.clone()).await?, mirrored(3, 0, 0));
        assert_eq!(folders.titles().await?, ["70", "71", "Work"]);
        assert_eq!(folders.mirror(remote).await?, Mirrored::default());
        Ok(())
    }

    /// The order done here goes to Instapaper and comes back the same, with
    /// the local folders still between the others.
    #[tokio::test]
    async fn an_order_pushed_to_instapaper_comes_back_unchanged() -> TestResult {
        let folders = Folders::open().await?;
        let server = FakeInstapaper::new();
        for title in ["A", "B", "C"] {
            server.add_folder(title);
        }
        folders.mirror(server.folders()).await?;
        let local = folders.create("Local", Local).await?.id;
        let ids: Vec<FolderId> = folders.list().await?.iter().map(|f| f.id).collect();
        folders.reorder(vec![ids[2], local, ids[0], ids[1]]).await?;
        let ordered = folders.list().await?;
        let order: Vec<remote::FolderPosition> = ordered
            .iter()
            .filter_map(|folder| {
                Some(remote::FolderPosition {
                    folder_id: folder.remote_id?,
                    position: folder.position,
                })
            })
            .collect();
        server.reorder_folders(&order).await?;
        assert_eq!(folders.mirror(server.folders()).await?, Mirrored::default());
        assert_eq!(folders.list().await?, ordered);
        assert_eq!(folders.titles().await?, ["C", "Local", "A", "B"]);
        Ok(())
    }

    /// A folder on Instapaper that holds bookmarks.
    fn holding(count: u64, folder: remote::Folder) -> remote::Folder {
        remote::Folder { count, ..folder }
    }

    /// The bookmarks of a folder did not change when it went or came back, so
    /// only a complete pull puts them in it again.
    #[tokio::test]
    async fn a_wrong_empty_list_asks_for_a_complete_pull_until_it_is_repaired() -> TestResult {
        let folders = Folders::open().await?;
        let right = vec![holding(1, on_instapaper(70, "Work", 1))];
        folders.mirror(right.clone()).await?;
        let work = folders.list().await?[0].id;
        folders.add_item(work, Instapaper, false).await?;
        // This one keeps the folder here, so the right list adds none.
        folders.add_item(work, Local, false).await?;

        let wrong = folders.mirror(Vec::new()).await?;
        assert_eq!((wrong.added, wrong.changed, wrong.removed), (0, 1, 0));
        assert!(wrong.needs_complete_pull());
        let repaired = folders.mirror(right.clone()).await?;
        let counts = (repaired.added, repaired.changed, repaired.removed);
        assert_eq!(counts, (0, 1, 0));
        assert!(repaired.needs_complete_pull());
        assert!(!folders.mirror(right).await?.needs_complete_pull());
        Ok(())
    }

    #[tokio::test]
    async fn a_deleted_folder_asks_for_a_complete_pull_if_it_held_an_item_of_instapaper(
    ) -> TestResult {
        for (held, asks) in [
            (Some(Instapaper), true),
            (Some(Local), false),
            (None, false),
        ] {
            let folders = Folders::open().await?;
            folders.mirror(vec![on_instapaper(70, "Work", 1)]).await?;
            let work = folders.list().await?[0].id;
            if let Some(residence) = held {
                folders.add_item(work, residence, true).await?;
            }
            let deleted = folders.mirror(Vec::new()).await?;
            assert_eq!(deleted.needs_complete_pull(), asks, "{held:?}");
        }
        Ok(())
    }

    #[tokio::test]
    async fn a_folder_that_arrives_asks_for_a_complete_pull_unless_it_is_empty() -> TestResult {
        for (count, asks) in [(2, true), (0, false)] {
            for here in [None, Some(Local), Some(Instapaper)] {
                let folders = Folders::open().await?;
                if let Some(residence) = here {
                    folders.create("Work", residence).await?;
                }
                let remote = vec![holding(count, on_instapaper(70, "Work", 1))];
                let arrived = folders.mirror(remote).await?;
                assert_eq!(arrived.needs_complete_pull(), asks, "{count} {here:?}");
            }
        }
        Ok(())
    }

    #[tokio::test]
    async fn a_list_with_the_same_folders_asks_for_no_complete_pull() -> TestResult {
        let folders = Folders::open().await?;
        let [work, home] = [on_instapaper(70, "Work", 1), on_instapaper(71, "Home", 2)]
            .map(|folder| holding(3, folder));
        folders.mirror(vec![work.clone(), home.clone()]).await?;
        for folder in folders.list().await? {
            folders.add_item(folder.id, Instapaper, false).await?;
        }
        let renamed = holding(3, on_instapaper(70, "Job", 1));
        let moved = holding(3, on_instapaper(70, "Job", 9));
        let emptied = on_instapaper(70, "Job", 9);
        for first in [work, renamed, moved, emptied] {
            let same = folders.mirror(vec![first, home.clone()]).await?;
            assert!(!same.needs_complete_pull());
        }
        Ok(())
    }

    /// What [`mirror`] tells the pull to do while an order waits in the outbox.
    #[tokio::test]
    async fn an_order_waiting_in_the_outbox_outlives_the_pull() -> TestResult {
        let folders = Folders::open().await?;
        let [a, b] = [on_instapaper(70, "A", 1), on_instapaper(71, "B", 2)];
        folders.mirror(vec![a.clone(), b.clone()]).await?;
        // Created offline and dragged to the top, before the pull links it.
        let new = folders.create("New", Instapaper).await?.id;
        let ids: Vec<FolderId> = folders.list().await?.iter().map(|f| f.id).collect();
        folders.reorder(vec![new, ids[0], ids[1]]).await?;
        assert_eq!(folders.titles().await?, ["New", "A", "B"]);

        let remote = vec![a, b, on_instapaper(72, "New", 3), on_instapaper(73, "C", 4)];
        folders
            .0
            .call(move |connection| {
                let transaction = connection.transaction()?;
                let order: Vec<FolderId> =
                    list(&transaction)?.iter().map(|folder| folder.id).collect();
                mirror(&transaction, &remote)?;
                reorder(&transaction, &order)?;
                Ok(transaction.commit()?)
            })
            .await?;
        assert_eq!(folders.titles().await?, ["New", "A", "B", "C"]);
        assert_eq!(
            folders.get(new).await?.remote_id,
            Some(remote::FolderId(72))
        );
        Ok(())
    }

    /// What [`link`] tells the outbox to do with a `Duplicate`.
    #[tokio::test]
    async fn a_folder_the_pull_brought_first_takes_the_items_of_its_double() -> TestResult {
        let folders = Folders::open().await?;
        let double = folders.create("Work", Instapaper).await?.id;
        let item = folders.add_item(double, Instapaper, true).await?;
        folders.mirror(vec![on_instapaper(70, "Job", 1)]).await?;
        let job = folders
            .0
            .call(move |connection| {
                let transaction = connection.transaction()?;
                let remote_id = remote::FolderId(70);
                if link(&transaction, double, remote_id) != Err(LibraryError::Duplicate) {
                    return Err(LibraryError::InvalidData);
                }
                let job = by_remote_id(&transaction, remote_id)?.ok_or(LibraryError::NotFound)?;
                transaction.execute(
                    "UPDATE items SET folder_id = ?2 WHERE folder_id = ?1",
                    params![double, job.id],
                )?;
                delete(&transaction, double)?;
                transaction.commit()?;
                Ok(job)
            })
            .await?;
        assert_eq!(folders.items().await?, [(item, Some(job.id), true)]);
        assert_eq!(folders.list().await?, [job]);
        Ok(())
    }

    // --- Leaving Instapaper --------------------------------------------------

    #[tokio::test]
    async fn a_folder_instapaper_refuses_becomes_local_in_its_place() -> TestResult {
        let folders = Folders::open().await?;
        let refused = folders.create("Refused", Instapaper).await?;
        let waiting = folders.create("Waiting", Instapaper).await?;
        let archived = folders.add_item(refused.id, Instapaper, true).await?;
        let local = folders.add_item(refused.id, Local, false).await?;
        let other = folders.add_item(waiting.id, Instapaper, false).await?;
        folders.make_local(refused.id).await?;
        let made = Folder {
            residence: Local,
            ..refused
        };
        assert_eq!(folders.list().await?, [made.clone(), waiting.clone()]);
        assert_eq!(
            folders.items().await?,
            [
                (archived, None, true),
                (local, Some(made.id), false),
                (other, Some(waiting.id), false),
            ]
        );
        // Again, nothing changes, and the folder can be renamed now.
        folders.make_local(made.id).await?;
        folders.rename(made.id, "Accepted").await?;
        assert_eq!(folders.titles().await?, ["Accepted", "Waiting"]);
        Ok(())
    }

    #[tokio::test]
    async fn a_folder_instapaper_has_is_not_made_local() -> TestResult {
        let folders = Folders::open().await?;
        let work = folders.create("Work", Instapaper).await?.id;
        folders.link(work, 70).await?;
        let item = folders.add_item(work, Instapaper, false).await?;
        let before = folders.list().await?;
        assert_eq!(folders.make_local(work).await, Err(LibraryError::Statement));
        assert_eq!(
            folders.make_local(FolderId(99)).await,
            Err(LibraryError::NotFound)
        );
        assert_eq!(folders.list().await?, before);
        assert_eq!(folders.items().await?, [(item, Some(work), false)]);
        Ok(())
    }

    #[tokio::test]
    async fn a_change_of_account_leaves_only_local_folders() -> TestResult {
        let folders = Folders::open().await?;
        let pushed = folders.create("Pushed", Instapaper).await?.id;
        folders.link(pushed, 70).await?;
        let emptied = folders.create("Emptied", Instapaper).await?.id;
        folders.link(emptied, 71).await?;
        let waiting = folders.create("Waiting", Instapaper).await?.id;
        let unsent = folders.create("Waiting and empty", Instapaper).await?;
        let local = folders.create("Local and empty", Local).await?;
        let kept = folders.add_item(pushed, Local, true).await?;
        let on_instapaper = folders.add_item(pushed, Instapaper, true).await?;
        let alone = folders.add_item(emptied, Instapaper, false).await?;
        let saved = folders.add_item(waiting, Local, false).await?;

        folders.detach_all().await?;
        let left = folders.list().await?;
        let titles: Vec<&str> = left.iter().map(|folder| folder.title.as_str()).collect();
        assert_eq!(
            titles,
            ["Pushed", "Waiting", "Waiting and empty", "Local and empty"]
        );
        for folder in &left {
            assert_eq!((folder.residence, folder.remote_id), (Local, None));
        }
        assert_eq!(left[2].id, unsent.id);
        assert_eq!(left.last(), Some(&local));
        assert_eq!(
            folders.items().await?,
            [
                (kept, Some(pushed), true),
                (on_instapaper, None, true),
                (alone, None, false),
                (saved, Some(waiting), false),
            ]
        );
        Ok(())
    }
}
