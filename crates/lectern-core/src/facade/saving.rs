// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! `save_url`, `upload` and `answer_unsynced`: the commands that make new
//! articles.
//!
//! **Written by the library side's executor** (part B). The plan
//! (`plans/TAR-060.md`, "Saving") says what each does. Each takes its place in
//! the articles' queue in the method (`order.articles()`), and counts itself in
//! with `core.alive()`.

use super::account::Unsynced;
use super::answer::Saved;
use super::app::Core;
use super::input::{Address, Document, SaveTo};
use super::task::Task;
use crate::instapaper::{ApiConnector, InstapaperApi};
use crate::secrets::SecretStore;

impl<C, S> Core<C, S>
where
    C: ApiConnector + 'static,
    C::Api: InstapaperApi,
    S: SecretStore + 'static,
{
    pub(super) fn save_url(&self, address: Address, to: SaveTo) -> Task<Saved> {
        Task::ready(self.unwritten((address, to)))
    }

    pub(super) fn upload(&self, document: Document) -> Task<Saved> {
        Task::ready(self.unwritten((document,)))
    }

    pub(super) fn answer_unsynced(&self, unsynced: Unsynced, send: bool) -> Task<()> {
        Task::ready(self.unwritten((unsynced, send)))
    }
}
