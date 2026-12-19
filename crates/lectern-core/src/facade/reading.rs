// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! `list`, `rows`, `item`, `search`, `search_page`, `text`, `image` and
//! `download_again`.
//!
//! **Written by the library side's executor** (part B). The queries are
//! `Attempt`s and are not in a queue; `search` goes through `core.inner.search`
//! (the gate whose guard is inside the closure of the library call); `text`
//! and `download_again` use the prefetcher in `core.inner.heavy` and the images
//! gate.

use super::answer::Search;
use super::app::Core;
use super::row::{ArticleText, Page, Row};
use super::task::{Attempt, Task};
use crate::content::images::CachedImage;
use crate::instapaper::{ApiConnector, InstapaperApi};
use crate::library::items::Cursor;
use crate::library::search::Scope;
use crate::library::types::{ItemId, View};
use crate::secrets::SecretStore;

impl<C, S> Core<C, S>
where
    C: ApiConnector + 'static,
    C::Api: InstapaperApi,
    S: SecretStore + 'static,
{
    pub(super) fn list(&self, view: View, after: Option<Cursor>, limit: u32) -> Attempt<Page> {
        Attempt::ready(self.unwritten((view, after, limit)))
    }

    pub(super) fn rows(&self, items: Vec<ItemId>) -> Attempt<Vec<Row>> {
        Attempt::ready(self.unwritten((items,)))
    }

    pub(super) fn item(&self, item: ItemId) -> Attempt<Row> {
        Attempt::ready(self.unwritten((item,)))
    }

    pub(super) fn search(&self, scope: Scope, typed: String) -> Attempt<Option<Search>> {
        Attempt::ready(self.unwritten((scope, typed)))
    }

    pub(super) fn search_page(
        &self,
        search: Search,
        start: usize,
        limit: usize,
    ) -> Attempt<Vec<Row>> {
        Attempt::ready(self.unwritten((search, start, limit)))
    }

    pub(super) fn text(&self, item: ItemId) -> Attempt<ArticleText> {
        Attempt::ready(self.unwritten((item,)))
    }

    pub(super) fn image(&self, address: String) -> Attempt<Option<CachedImage>> {
        Attempt::ready(self.unwritten((address,)))
    }

    pub(super) fn download_again(&self, item: ItemId) -> Task<()> {
        Task::ready(self.unwritten((item,)))
    }
}
