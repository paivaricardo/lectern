// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! `move_to`, `set_liked`, `add_tag`, `remove_tag`, `delete` and
//! `record_progress`: the commands on one article.
//!
//! **Written by the library side's executor** (part B). The plan
//! (`plans/TAR-060.md`, "The commands") says what each does. Each takes its
//! place in the articles' queue in the method, counts itself in with
//! `core.alive()`, and leaves its entry of Undo with `core.push_undo`.

use super::app::Core;
use super::input::{Destination, Fraction, Name};
use super::task::Task;
use super::undo::UndoId;
use crate::instapaper::{ApiConnector, InstapaperApi};
use crate::library::types::{ItemId, TagId};
use crate::secrets::SecretStore;

impl<C, S> Core<C, S>
where
    C: ApiConnector + 'static,
    C::Api: InstapaperApi,
    S: SecretStore + 'static,
{
    pub(super) fn move_to(&self, item: ItemId, to: Destination) -> Task<Option<UndoId>> {
        Task::ready(self.unwritten((item, to)))
    }

    pub(super) fn set_liked(&self, item: ItemId, liked: bool) -> Task<Option<UndoId>> {
        Task::ready(self.unwritten((item, liked)))
    }

    pub(super) fn add_tag(&self, item: ItemId, name: Name) -> Task<Option<UndoId>> {
        Task::ready(self.unwritten((item, name)))
    }

    pub(super) fn remove_tag(&self, item: ItemId, tag: TagId) -> Task<Option<UndoId>> {
        Task::ready(self.unwritten((item, tag)))
    }

    pub(super) fn delete(&self, item: ItemId) -> Task<UndoId> {
        Task::ready(self.unwritten((item,)))
    }

    pub(super) fn record_progress(
        &self,
        item: ItemId,
        place: Fraction,
        seen: Fraction,
    ) -> Task<()> {
        Task::ready(self.unwritten((item, place, seen)))
    }
}
