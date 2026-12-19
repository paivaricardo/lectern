// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! `create_folder`, `rename_folder`, `delete_folder`, `reorder_folders`,
//! `create_tag` and `rename_tag`.
//!
//! **Written by the library side's executor** (part B). See `items.rs` for how
//! a command is made.

use super::app::Core;
use super::input::Name;
use super::task::Task;
use super::undo::UndoId;
use crate::instapaper::{ApiConnector, InstapaperApi};
use crate::library::types::{Folder, FolderId, Tag, TagId};
use crate::secrets::SecretStore;

impl<C, S> Core<C, S>
where
    C: ApiConnector + 'static,
    C::Api: InstapaperApi,
    S: SecretStore + 'static,
{
    pub(super) fn create_folder(&self, name: Name) -> Task<Folder> {
        Task::ready(self.unwritten((name,)))
    }

    pub(super) fn rename_folder(&self, folder: FolderId, name: Name) -> Task<UndoId> {
        Task::ready(self.unwritten((folder, name)))
    }

    pub(super) fn delete_folder(&self, folder: FolderId) -> Task<UndoId> {
        Task::ready(self.unwritten((folder,)))
    }

    pub(super) fn reorder_folders(&self, order: Vec<FolderId>) -> Task<UndoId> {
        Task::ready(self.unwritten((order,)))
    }

    pub(super) fn create_tag(&self, name: Name) -> Task<Tag> {
        Task::ready(self.unwritten((name,)))
    }

    pub(super) fn rename_tag(&self, tag: TagId, name: Name) -> Task<Option<UndoId>> {
        Task::ready(self.unwritten((tag, name)))
    }
}
