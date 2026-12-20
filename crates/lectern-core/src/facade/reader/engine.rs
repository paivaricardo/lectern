// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! "Search the Web", in the core. Written by TAR-095 (`reader/engine.rs` has
//! the engines and builds the address; this file reads the engine of the
//! settings). The promise is in
//! [`ReaderDoor::web_search_address`](super::ReaderDoor::web_search_address).

use super::not_built;
use crate::facade::app::Core;
use crate::facade::task::Attempt;
use crate::instapaper::{ApiConnector, InstapaperApi};
use crate::secrets::SecretStore;

impl<C, S> Core<C, S>
where
    C: ApiConnector + 'static,
    C::Api: InstapaperApi,
    S: SecretStore + 'static,
{
    pub(super) fn web_search_address(&self, selection: String) -> Attempt<String> {
        let _ = (self, selection);
        Attempt::ready(not_built())
    }
}
