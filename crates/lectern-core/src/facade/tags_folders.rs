// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! `create_folder`, `rename_folder`, `delete_folder`, `reorder_folders`,
//! `create_tag` and `rename_tag`.
//!
//! They are made as every command of the library side is (see
//! [`items`](super::items)): in the order called, in one transaction that
//! also reads what the entry of Undo needs, and with the events sent after the
//! entry. The creation of a folder or a tag has no entry of Undo (decision 13
//! of the plan), and so has no event `Undo`.
//!
//! What a folder or a tag looks like in a row (its title, its name) is read
//! when the row is made, so what renames or takes one away also says
//! `Articles::Unknown`: the rows that a screen shows have a name that is no
//! longer true, and nobody listed them.

use super::app::Core;
use super::events::{Articles, Event};
use super::input::Name;
use super::items::hold_back;
use super::task::Task;
use super::undo::{Step, UndoId, UndoKind};
use crate::instapaper::{ApiConnector, InstapaperApi};
use crate::library::types::{Folder, FolderId, Tag, TagId};
use crate::library::{folders, tags};
use crate::secrets::SecretStore;
use crate::sync::outbox;

impl<C, S> Core<C, S>
where
    C: ApiConnector + 'static,
    C::Api: InstapaperApi,
    S: SecretStore + 'static,
{
    pub(super) fn create_folder(&self, name: Name) -> Task<Folder> {
        self.command(
            move |transaction, now| outbox::create_folder(transaction, name.as_str(), now),
            |core, folder| {
                core.publish(Event::Folders);
                core.queued();
                folder
            },
        )
    }

    pub(super) fn rename_folder(&self, folder: FolderId, name: Name) -> Task<UndoId> {
        self.command(
            move |transaction, _now| {
                let before = folders::get(transaction, folder)?.title;
                folders::rename(transaction, folder, name.as_str())?;
                Ok(before)
            },
            move |core, before| {
                let undo = core.push_undo(
                    UndoKind::RenameFolder,
                    Step::RenameFolder { folder, before },
                );
                core.publish(Event::Folders);
                core.publish(Event::Articles(Articles::Unknown));
                undo
            },
        )
    }

    pub(super) fn delete_folder(&self, folder: FolderId) -> Task<UndoId> {
        self.command(
            move |transaction, now| outbox::delete_folder(transaction, folder, now, hold_back(now)),
            |core, deleted| {
                let undo = core.push_undo(
                    UndoKind::DeleteFolder,
                    Step::DeleteFolder(Box::new(deleted)),
                );
                core.publish(Event::Folders);
                core.publish(Event::Articles(Articles::Unknown));
                core.queued();
                undo
            },
        )
    }

    pub(super) fn reorder_folders(&self, order: Vec<FolderId>) -> Task<UndoId> {
        self.command(
            move |transaction, now| {
                let before = folders::list(transaction)?
                    .iter()
                    .map(|folder| folder.id)
                    .collect::<Vec<_>>();
                outbox::reorder_folders(transaction, &order, now)?;
                Ok(before)
            },
            |core, before| {
                let undo =
                    core.push_undo(UndoKind::ReorderFolders, Step::ReorderFolders { before });
                core.publish(Event::Folders);
                core.queued();
                undo
            },
        )
    }

    pub(super) fn create_tag(&self, name: Name) -> Task<Tag> {
        self.command(
            move |transaction, now| {
                let tag = outbox::create_tag(transaction, name.as_str(), now)?;
                tags::get(transaction, tag)
            },
            |core, tag| {
                core.publish(Event::Tags);
                core.queued();
                tag
            },
        )
    }

    pub(super) fn rename_tag(&self, tag: TagId, name: Name) -> Task<Option<UndoId>> {
        self.command(
            move |transaction, now| {
                let before = tags::get(transaction, tag)?.name;
                let changed = outbox::rename_tag(transaction, tag, name.as_str(), now)?;
                Ok(changed.then_some(before))
            },
            move |core, before| {
                let before = before?;
                let undo = core.push_undo(UndoKind::RenameTag, Step::RenameTag { tag, before });
                core.publish(Event::Tags);
                core.publish(Event::Articles(Articles::Unknown));
                core.queued();
                Some(undo)
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::super::events::{Articles, Event};
    use super::super::input::Destination;
    use super::super::items::support::{drained, World};
    use super::super::undo::UndoKind;
    use super::super::FacadeError;
    use super::*;
    use crate::library::types::Residence;
    use crate::library::{folders, tags, LibraryError};

    fn name(typed: &str) -> Name {
        Name::new(typed).expect("a name")
    }

    async fn titles(world: &World) -> Vec<String> {
        world
            .sql(|c| Ok(folders::list(c)?.into_iter().map(|f| f.title).collect()))
            .await
    }

    async fn outbox_actions(world: &World) -> Vec<String> {
        world
            .sql(|c| {
                Ok(c.prepare("SELECT action FROM outbox ORDER BY id")?
                    .query_map([], |row| row.get::<_, String>(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()?)
            })
            .await
    }

    // --- create_folder ---------------------------------------------------------

    #[tokio::test]
    async fn a_folder_made_with_the_switch_off_lives_only_in_lectern_and_nothing_leaves() {
        let world = World::connected().await;
        world.switch(false).await;
        let mut events = world.events().await;
        let made = world
            .core
            .create_folder(name("Reading"))
            .await
            .expect("a folder");
        assert_eq!(made.title, "Reading");
        assert_eq!(made.residence, Residence::Local);
        assert_eq!(drained(&mut events).await, [Event::Folders]);
        assert_eq!(outbox_actions(&world).await, Vec::<String>::new());
        assert_eq!(world.fake.calls(), []);
        assert_eq!(world.core.last_undo(), None, "a creation has no undo");
    }

    #[tokio::test]
    async fn a_folder_made_with_the_switch_on_lives_on_instapaper_and_waits_in_the_outbox() {
        let world = World::connected().await;
        let made = world
            .core
            .create_folder(name("Reading"))
            .await
            .expect("a folder");
        assert_eq!(made.residence, Residence::Instapaper);
        assert_eq!(outbox_actions(&world).await, ["create_folder"]);
        assert_eq!(world.fake.calls(), [], "it waits for a cycle");
    }

    #[tokio::test]
    async fn a_folder_with_a_name_that_is_taken_is_a_duplicate_whatever_the_case() {
        let world = World::new().await;
        world
            .core
            .create_folder(name("Reading"))
            .await
            .expect("a folder");
        let mut events = world.events().await;
        assert_eq!(
            world.core.create_folder(name("reading")).await,
            Err(FacadeError::Library(LibraryError::Duplicate))
        );
        assert_eq!(drained(&mut events).await, []);
        assert_eq!(titles(&world).await, ["Reading"]);
    }

    // --- rename_folder ---------------------------------------------------------

    #[tokio::test]
    async fn renaming_a_local_folder_keeps_the_old_name_for_the_undo_and_tells_the_rows() {
        let world = World::new().await;
        let folder = world.folder("Reading", Residence::Local).await;
        let mut events = world.events().await;
        let undo = world
            .core
            .rename_folder(folder, name("Later"))
            .await
            .expect("renamed");
        assert!(world.core.can_undo(undo));
        assert_eq!(titles(&world).await, ["Later"]);
        assert_eq!(
            drained(&mut events).await,
            [
                Event::Undo(Some(UndoKind::RenameFolder)),
                Event::Folders,
                Event::Articles(Articles::Unknown)
            ]
        );
    }

    #[tokio::test]
    async fn a_folder_of_instapaper_cannot_be_renamed_and_nothing_changes() {
        let world = World::connected().await;
        let folder = world.folder("Reading", Residence::Instapaper).await;
        let mut events = world.events().await;
        assert_eq!(
            world.core.rename_folder(folder, name("Later")).await,
            Err(FacadeError::Library(LibraryError::RemoteFolder))
        );
        assert_eq!(
            world.core.rename_folder(FolderId(404), name("Later")).await,
            Err(FacadeError::Library(LibraryError::NotFound))
        );
        let other = world.folder("Other", Residence::Local).await;
        assert_eq!(
            world.core.rename_folder(other, name("reading")).await,
            Err(FacadeError::Library(LibraryError::Duplicate))
        );
        assert_eq!(titles(&world).await, ["Reading", "Other"]);
        assert_eq!(world.core.last_undo(), None);
        assert_eq!(drained(&mut events).await, []);
        assert_eq!(world.fake.calls(), []);
    }

    // --- delete_folder ---------------------------------------------------------

    #[tokio::test]
    async fn deleting_a_folder_sends_its_articles_back_to_to_read_and_leaves_an_entry() {
        let world = World::new().await;
        let folder = world.folder("Reading", Residence::Local).await;
        let item = world.article(Residence::Local, 100).await;
        world
            .core
            .move_to(item, Destination::Folder(folder))
            .await
            .expect("moved");
        let mut events = world.events().await;
        let undo = world.core.delete_folder(folder).await.expect("deleted");
        assert!(world.core.can_undo(undo));
        assert_eq!(world.core.last_undo(), Some(UndoKind::DeleteFolder));
        assert_eq!(titles(&world).await, Vec::<String>::new());
        let stored = world
            .sql(move |c| crate::library::items::get(c, item))
            .await;
        assert_eq!(stored.folder_id, None);
        assert_eq!(
            drained(&mut events).await,
            [
                Event::Undo(Some(UndoKind::DeleteFolder)),
                Event::Folders,
                Event::Articles(Articles::Unknown)
            ]
        );
        assert_eq!(
            world.core.delete_folder(folder).await,
            Err(FacadeError::Library(LibraryError::NotFound))
        );
        assert_eq!(drained(&mut events).await, []);
    }

    #[tokio::test]
    async fn the_delete_of_a_folder_of_instapaper_is_held_back_for_the_undo() {
        let world = World::connected().await;
        let folder = world.folder("Reading", Residence::Instapaper).await;
        world
            .sql(move |c| {
                c.execute("UPDATE folders SET remote_id = 55 WHERE id = ?1", [folder])?;
                Ok(())
            })
            .await;
        let now = world.now();
        world.core.delete_folder(folder).await.expect("deleted");
        let held = world
            .sql(|c| {
                Ok(c.query_row(
                    "SELECT not_before FROM outbox WHERE action = 'delete_folder'",
                    [],
                    |row| row.get::<_, i64>(0),
                )?)
            })
            .await;
        assert_eq!(held, now + 10);
        assert_eq!(world.fake.calls(), []);
    }

    // --- reorder_folders -------------------------------------------------------

    #[tokio::test]
    async fn reordering_folders_puts_them_in_the_new_order_and_keeps_the_old_one_for_the_undo() {
        let world = World::new().await;
        let a = world.folder("A", Residence::Local).await;
        let b = world.folder("B", Residence::Local).await;
        let c = world.folder("C", Residence::Local).await;
        let mut events = world.events().await;
        let undo = world
            .core
            .reorder_folders(vec![c, a, b])
            .await
            .expect("reordered");
        assert!(world.core.can_undo(undo));
        assert_eq!(titles(&world).await, ["C", "A", "B"]);
        assert_eq!(
            drained(&mut events).await,
            [Event::Undo(Some(UndoKind::ReorderFolders)), Event::Folders]
        );
        // A list that is older, with a folder gone and one left out, is fine.
        world.core.delete_folder(b).await.expect("deleted");
        world
            .core
            .reorder_folders(vec![FolderId(404), a])
            .await
            .expect("reordered");
        assert_eq!(titles(&world).await, ["C", "A"]);
    }

    // --- create_tag and rename_tag ---------------------------------------------

    #[tokio::test]
    async fn a_tag_made_comes_back_whole_and_a_second_of_the_same_name_is_a_duplicate() {
        let world = World::connected().await;
        let mut events = world.events().await;
        let tag = world.core.create_tag(name("Rust")).await.expect("a tag");
        assert_eq!(tag.name, "Rust");
        assert_eq!(drained(&mut events).await, [Event::Tags]);
        assert_eq!(world.core.last_undo(), None, "a creation has no undo");
        assert_eq!(
            world.core.create_tag(name("rust")).await,
            Err(FacadeError::Library(LibraryError::Duplicate))
        );
        assert_eq!(drained(&mut events).await, []);
        assert_eq!(outbox_actions(&world).await, ["create_tag"]);
        assert_eq!(world.fake.calls(), []);
    }

    #[tokio::test]
    async fn a_tag_renamed_leaves_an_entry_and_the_same_name_leaves_none() {
        let world = World::new().await;
        let tag = world.core.create_tag(name("Rust")).await.expect("a tag").id;
        let mut events = world.events().await;
        let undo = world
            .core
            .rename_tag(tag, name("Crabs"))
            .await
            .expect("renamed")
            .expect("an entry");
        assert!(world.core.can_undo(undo));
        let stored = world.sql(move |c| tags::get(c, tag)).await;
        assert_eq!(stored.name, "Crabs");
        assert_eq!(
            drained(&mut events).await,
            [
                Event::Undo(Some(UndoKind::RenameTag)),
                Event::Tags,
                Event::Articles(Articles::Unknown)
            ]
        );
        assert_eq!(world.core.rename_tag(tag, name("Crabs")).await, Ok(None));
        let other = world.core.create_tag(name("Go")).await.expect("a tag").id;
        let _ = drained(&mut events).await;
        assert_eq!(
            world.core.rename_tag(other, name("crabs")).await,
            Err(FacadeError::Library(LibraryError::Duplicate))
        );
        assert_eq!(
            world.core.rename_tag(TagId(404), name("Nothing")).await,
            Err(FacadeError::Library(LibraryError::NotFound))
        );
        assert_eq!(drained(&mut events).await, []);
    }

    #[tokio::test]
    async fn no_folder_or_tag_command_asks_instapaper_with_the_switch_off_or_no_account() {
        for connected in [false, true] {
            let world = if connected {
                let world = World::connected().await;
                world.switch(false).await;
                world
            } else {
                World::new().await
            };
            let folder = world
                .core
                .create_folder(name("One"))
                .await
                .expect("a folder")
                .id;
            let two = world
                .core
                .create_folder(name("Two"))
                .await
                .expect("a folder")
                .id;
            world
                .core
                .rename_folder(folder, name("Uno"))
                .await
                .expect("renamed");
            world
                .core
                .reorder_folders(vec![two, folder])
                .await
                .expect("reordered");
            world.core.delete_folder(two).await.expect("deleted");
            let tag = world.core.create_tag(name("Rust")).await.expect("a tag").id;
            world
                .core
                .rename_tag(tag, name("Crabs"))
                .await
                .expect("renamed");
            assert_eq!(world.fake.calls(), [], "connected: {connected}");
        }
    }

    /// What `Status.waiting` says after a command that queued something.
    async fn tells_the_waiting(world: &World, what: &str) {
        let (told, held) = world.waiting_told().await;
        assert!(held > 0, "{what} queued nothing");
        assert_eq!(told, held, "{what}: the status does not say what waits");
    }

    #[tokio::test]
    async fn every_command_of_the_lists_that_queues_tells_how_many_changes_wait() {
        let world = World::connected().await;
        world.core.create_folder(name("Work")).await.expect("made");
        tells_the_waiting(&world, "create_folder").await;

        let world = World::connected().await;
        let (one, two) = (
            world.folder("One", Residence::Instapaper).await,
            world.folder("Two", Residence::Instapaper).await,
        );
        world
            .core
            .reorder_folders(vec![two, one])
            .await
            .expect("reordered");
        tells_the_waiting(&world, "reorder_folders").await;

        let world = World::connected().await;
        let folder = world.folder("One", Residence::Instapaper).await;
        // Instapaper has it: there is something to delete there.
        world
            .sql(move |c| {
                c.execute("UPDATE folders SET remote_id = 9 WHERE id = ?1", [folder])?;
                Ok(())
            })
            .await;
        world.core.delete_folder(folder).await.expect("deleted");
        tells_the_waiting(&world, "delete_folder").await;

        let world = World::connected().await;
        world.core.create_tag(name("rust")).await.expect("made");
        tells_the_waiting(&world, "create_tag").await;

        let world = World::connected().await;
        // A tag that lives on Instapaper already.
        let tag = world
            .sql(|c| {
                c.execute("INSERT INTO tags (remote_id, name) VALUES (5, 'rust')", [])?;
                Ok(crate::library::types::TagId(c.last_insert_rowid()))
            })
            .await;
        world
            .core
            .rename_tag(tag, name("rustlang"))
            .await
            .expect("renamed");
        tells_the_waiting(&world, "rename_tag").await;
    }
}
