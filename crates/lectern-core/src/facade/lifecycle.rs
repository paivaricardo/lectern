// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Starting and closing the core.
//!
//! **Written by the engine's executor** (part B). What is here is the
//! signature of the two entry points, which `app.rs` and `door_impl.rs` call:
//! the plan (`plans/TAR-060.md`, "Startup" and "`close`") says what each does,
//! in order.

use super::app::Core;
use super::task::Task;
use crate::instapaper::{ApiConnector, InstapaperApi};
use crate::secrets::SecretStore;

/// Starts what must not hold the screens back, after the core is built: the
/// startup task (the heavy parts, the clean-up of the cache, the keyring, the
/// scheduler). Does not wait. Part B writes it.
pub(super) fn start<C: ApiConnector, S>(_core: &Core<C, S>) {}

impl<C, S> Core<C, S>
where
    C: ApiConnector + 'static,
    C::Api: InstapaperApi,
    S: SecretStore + 'static,
{
    /// `Door::close`: closes the core, in the order of the plan.
    pub(super) fn close(&self) -> Task<()> {
        Task::ready(self.unwritten(()))
    }
}
