// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The one door of the core: every interface (GTK now, Qt in 2028) talks to
//! it through commands, queries and a stream of events, and holds no
//! business logic of its own.
//!
//! TAR-060 owns this folder: it adds its files and their `pub mod` lines
//! here. The contract (TAR-036) only fixes [`FacadeError`].

use std::io;

use crate::content::ContentError;
use crate::instapaper::ApiError;
use crate::library::LibraryError;
use crate::secrets::SecretError;
use crate::sync::SyncError;

/// Why a command or a query of the facade failed. The interface turns each
/// variant into its own translated sentence.
///
/// It is flat: an error of the sync engine arrives as the same variant as
/// one from the facade's own call (`From<SyncError>` unwraps it), so the
/// interface matches one path for each cause, and never `Api` both directly
/// and inside a `Sync`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FacadeError {
    /// The app's folders (data and cache) could not be found.
    #[error("the app's folders could not be found")]
    Paths,
    /// The app's folders could not be created or read.
    #[error("the app's folders could not be used ({0})")]
    Io(io::ErrorKind),
    /// The command needs the network, and the interface reports it offline.
    #[error("the network is offline")]
    Offline,
    /// The command needs an Instapaper account, and none is connected
    /// ([`SyncError::NotConnected`]).
    #[error("no Instapaper account is connected")]
    NotConnected,
    /// Instapaper refused the token given to connect the account: nothing
    /// was stored ([`SyncError::InvalidToken`]).
    #[error("Instapaper refused the token")]
    InvalidToken,
    #[error(transparent)]
    Library(#[from] LibraryError),
    #[error(transparent)]
    Api(#[from] ApiError),
    #[error(transparent)]
    Content(#[from] ContentError),
    #[error(transparent)]
    Secret(#[from] SecretError),
}

impl From<SyncError> for FacadeError {
    fn from(error: SyncError) -> Self {
        match error {
            SyncError::NotConnected => Self::NotConnected,
            SyncError::InvalidToken => Self::InvalidToken,
            SyncError::Api(error) => Self::Api(error),
            SyncError::Library(error) => Self::Library(error),
            SyncError::Content(error) => Self::Content(error),
            SyncError::Secret(error) => Self::Secret(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sync_error_arrives_as_the_same_cause() {
        let cases = [
            (SyncError::NotConnected, FacadeError::NotConnected),
            (SyncError::InvalidToken, FacadeError::InvalidToken),
            (
                SyncError::Api(ApiError::Unauthorized),
                FacadeError::Api(ApiError::Unauthorized),
            ),
            (
                SyncError::Library(LibraryError::NotFound),
                FacadeError::Library(LibraryError::NotFound),
            ),
            (
                SyncError::Content(ContentError::Empty),
                FacadeError::Content(ContentError::Empty),
            ),
            (
                SyncError::Secret(SecretError::Locked),
                FacadeError::Secret(SecretError::Locked),
            ),
        ];
        for (sync, facade) in cases {
            assert_eq!(FacadeError::from(sync), facade);
        }
    }
}
