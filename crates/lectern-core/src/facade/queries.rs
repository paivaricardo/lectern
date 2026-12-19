// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The methods of [`Door`](super::door::Door) that are written: what the
//! interface follows, and the queries that only read the library. Their
//! promises are in `door.rs`.

use super::app::{locked, Core};
use super::events::Events;
use super::input::Address;
use super::row::{FolderEntry, MoveChoices, Sidebar};
use super::state::{Settings, Status};
use super::task::Attempt;
use super::undo::{UndoId, UndoKind};
use crate::instapaper::{ApiConnector, InstapaperApi};
use crate::library::settings::SYNC_INTERVAL;
use crate::library::tags::{self, TagCount};
use crate::library::types::{Folder, Item, ItemId, TagId};
use crate::library::{folders, items};
use crate::secrets::SecretStore;

impl<C, S> Core<C, S>
where
    C: ApiConnector + 'static,
    C::Api: InstapaperApi,
    S: SecretStore + 'static,
{
    pub(super) fn subscribe(&self) -> Events {
        self.inner.events.subscribe()
    }

    pub(super) fn status(&self) -> Status {
        locked(&self.inner.status).clone()
    }

    pub(super) fn last_undo(&self) -> Option<UndoKind> {
        locked(&self.inner.undo).last().map(|(_, kind)| kind)
    }

    pub(super) fn can_undo(&self, id: UndoId) -> bool {
        locked(&self.inner.undo).contains(id)
    }

    pub(super) fn sidebar(&self, top_tags: usize, open_tag: Option<TagId>) -> Attempt<Sidebar> {
        self.read(move |connection| Sidebar::read(connection, top_tags, open_tag))
    }

    pub(super) fn folders(&self) -> Attempt<Vec<Folder>> {
        self.read(folders::list)
    }

    pub(super) fn folder_entries(&self) -> Attempt<Vec<FolderEntry>> {
        self.read(|connection| Ok(Sidebar::read(connection, 0, None)?.folders))
    }

    pub(super) fn tags(&self, prefix: String, limit: usize) -> Attempt<Vec<TagCount>> {
        self.read(move |connection| tags::complete(connection, &prefix, limit))
    }

    pub(super) fn move_choices(&self, item: ItemId) -> Attempt<MoveChoices> {
        self.read(move |connection| MoveChoices::read(connection, item))
    }

    pub(super) fn item_for_address(&self, address: &Address) -> Attempt<Option<Item>> {
        let address = address.as_str().to_owned();
        self.read(move |connection| items::find_by_url(connection, &address))
    }

    pub(super) fn settings(&self) -> Attempt<Settings> {
        self.read(|connection| {
            Ok(Settings {
                sync_interval: SYNC_INTERVAL.read(connection)?,
            })
        })
    }
}
