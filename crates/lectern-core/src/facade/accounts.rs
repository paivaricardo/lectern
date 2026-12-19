// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The commands of the account: `connect`, `replace_account`, `disconnect`,
//! `finish_disconnect`, `set_sync`, `set_sync_interval` and `sync_now`.
//!
//! **Written by the engine's executor** (part B). The plan
//! (`plans/TAR-060.md`, "The account") says what each does. Each takes its
//! place in the account's queue in the method (`order.account()`), raises the
//! pause there too (`core.pause()`), and counts itself in with `core.alive()`.

use std::future::{ready, Future};

use super::account::{Connection, Disconnected, Question, Unsynced};
use super::app::Core;
use super::order::Held;
use super::task::{Attempt, Task};
use super::undo::{UndoId, UndoOutcome};
use super::FacadeError;
use crate::instapaper::{ApiConnector, InstapaperApi};
use crate::library::settings::SyncInterval;
use crate::secrets::Secret;
use crate::secrets::SecretStore;

impl<C, S> Core<C, S>
where
    C: ApiConnector + 'static,
    C::Api: InstapaperApi,
    S: SecretStore + 'static,
{
    pub(super) fn connect(&self, token: Secret) -> Attempt<Connection> {
        Attempt::ready(self.unwritten((token,)))
    }

    pub(super) fn replace_account(&self, question: Question) -> Attempt<Connection> {
        Attempt::ready(self.unwritten((question,)))
    }

    pub(super) fn disconnect(&self) -> Task<Disconnected> {
        Task::ready(self.unwritten(()))
    }

    pub(super) fn finish_disconnect(&self, undo: UndoId) -> Task<()> {
        Task::ready(self.unwritten((undo,)))
    }

    pub(super) fn set_sync(&self, on: bool) -> Task<Option<Unsynced>> {
        Task::ready(self.unwritten((on,)))
    }

    pub(super) fn set_sync_interval(&self, interval: SyncInterval) -> Task<()> {
        Task::ready(self.unwritten((interval,)))
    }

    pub(super) fn sync_now(&self) -> Task<()> {
        Task::ready(self.unwritten(()))
    }
}

/// What `undoing.rs` calls for an entry of `Step::Disconnect`.
#[doc(hidden)]
impl<C, S> Core<C, S>
where
    C: ApiConnector + 'static,
    C::Api: InstapaperApi,
    S: SecretStore + 'static,
{
    /// Undoes the disconnect of the account (`account::undo_disconnect`, which
    /// reads the token back), builds the client, puts the switch where it was,
    /// and wakes the scheduler. `held` is what `order::undo_turns` gave: it
    /// holds the account's place, which this needs and which only the undo of
    /// a disconnect takes. Written by the engine; until then it answers
    /// `Unwritten`.
    pub fn undo_disconnect(
        &self,
        held: &Held,
    ) -> impl Future<Output = Result<UndoOutcome, FacadeError>> + Send {
        ready(self.unwritten(held.account.is_some()))
    }
}
