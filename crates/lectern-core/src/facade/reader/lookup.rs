// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Look Up and Copy Quote, in the core. Written by TAR-095 (`reader/lookup.rs`
//! reads the answers and `reader/quote.rs` writes the quote; this file asks
//! the network and the cache `Paths::lookups`). The promises are in
//! [`ReaderDoor`](super::ReaderDoor).

use super::not_built;
use crate::facade::app::Core;
use crate::facade::task::Attempt;
use crate::instapaper::{ApiConnector, InstapaperApi};
use crate::library::types::ItemId;
use crate::reader::lookup::{Entry, LookupState, Summary};
use crate::secrets::SecretStore;

impl<C, S> Core<C, S>
where
    C: ApiConnector + 'static,
    C::Api: InstapaperApi,
    S: SecretStore + 'static,
{
    pub(super) fn look_up(
        &self,
        word: String,
        language: Option<String>,
    ) -> Attempt<LookupState<Entry>> {
        let _ = (self, word, language);
        Attempt::ready(not_built())
    }

    pub(super) fn look_up_summary(
        &self,
        title: String,
        language: Option<String>,
    ) -> Attempt<LookupState<Summary>> {
        let _ = (self, title, language);
        Attempt::ready(not_built())
    }

    pub(super) fn copy_quote(&self, item: ItemId, selection: String) -> Attempt<String> {
        let _ = (self, item, selection);
        Attempt::ready(not_built())
    }
}
