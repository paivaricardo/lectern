// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Para ler and Instapaper together (ARC-11), only with the account
//! connected and the switch "Sincronizar Para ler com o Instapaper" on
//! (DEC-020): the account (`account.rs`, TAR-056), the pull of the changes
//! (`pull.rs`, TAR-057), the outbox of the actions done here (`outbox.rs`,
//! TAR-058) and the prefetch of the text and images (`prefetch.rs`,
//! TAR-059).
//!
//! The engine is generic over [`InstapaperApi`](crate::instapaper::InstapaperApi)
//! and [`SecretStore`](crate::secrets::SecretStore), so its tests run on the
//! fake API and the in-memory store.

pub mod account;
pub mod outbox;
pub mod prefetch;
pub mod pull;

use crate::content::ContentError;
use crate::instapaper::ApiError;
use crate::library::LibraryError;
use crate::secrets::SecretError;

/// Why a sync step failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SyncError {
    /// The step needs an Instapaper account, and none is connected.
    #[error("no Instapaper account is connected")]
    NotConnected,
    /// Instapaper refused the token given to connect the account, or the token
    /// cannot be sent at all: nothing was stored.
    #[error("Instapaper refused the token")]
    InvalidToken,
    #[error(transparent)]
    Api(#[from] ApiError),
    #[error(transparent)]
    Library(#[from] LibraryError),
    #[error(transparent)]
    Content(#[from] ContentError),
    #[error(transparent)]
    Secret(#[from] SecretError),
}
