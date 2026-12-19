// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! `undo` and `undo_last`.
//!
//! **Written by the library side's executor** (part B). Each takes a place in
//! both queues with `order.both()`, waits with `order::undo_turns` for the
//! articles' and lets go of the account's unless the entry is a disconnect, and
//! takes the entry out with `core.take_undo`. The undo of a disconnect is the
//! engine's: it calls `accounts::undo_disconnect`, which the engine's executor
//! writes (a function of `accounts.rs` with the signature in the plan).

use super::app::Core;
use super::task::Task;
use super::undo::{UndoId, Undone};
use crate::instapaper::{ApiConnector, InstapaperApi};
use crate::secrets::SecretStore;

impl<C, S> Core<C, S>
where
    C: ApiConnector + 'static,
    C::Api: InstapaperApi,
    S: SecretStore + 'static,
{
    pub(super) fn undo(&self, id: UndoId) -> Task<Undone> {
        Task::ready(self.unwritten((id,)))
    }

    pub(super) fn undo_last(&self) -> Task<Option<Undone>> {
        Task::ready(self.unwritten(()))
    }
}
