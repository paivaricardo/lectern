// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The one door of the core: every interface (GTK now, Qt in 2028) talks to
//! it through commands, queries and a stream of events, and holds no
//! business logic of its own.
//!
//! TAR-060 owns this folder: it adds its files and their `pub mod` lines
//! here. The contract (TAR-036) only fixes [`FacadeError`]. The design, the
//! order of the locks and the list of tests are in `plans/TAR-060.md`.
//!
//! # Reading order
//!
//! - [`app`]: [`AppCore`], the one value an interface holds (a concrete type
//!   that hides every generic one behind a [`Door`]), and [`Core`], what is
//!   behind it.
//! - [`door`]: every command and query, with what it answers when there is no
//!   network, no account, or the switch is off.
//! - [`task`]: what a command or a query hands back, a future that is already
//!   running on the core's runtime and that the thread of GTK never waits for.
//! - [`events`]: what changed, so that a list reloads only what it must.
//! - [`list`]: the order of a list, and what part of it a screen has loaded.
//! - [`state`], [`notice`], [`row`], [`answer`], [`account`], [`undo`], [`input`],
//!   [`paths`]: the values that go in and out.
//! - [`order`]: how the commands keep the order they were called in.
//! - [`ReaderDoor`]: what the reading screen asks besides [`Door`], which stays
//!   as it is (TAR-088); `AppCore` implements it, and a screen imports the trait.
//! - `testing` (with the `testing` feature): a core on a fake Instapaper, for
//!   the tests of an interface.
//!
//! # What is written
//!
//! The contract is final and written: every public type, and every command and
//! query as a method of [`door::Door`]. [`lifecycle`] and the engine
//! (`scheduler`, `accounts`, `session`) are one half, the library's commands
//! (`saving`, `items`, `tags_folders`, `undoing`, `reading`) the other, with no
//! file in common.

pub mod account;
pub mod answer;
pub mod app;
pub mod door;
pub mod events;
pub mod input;
pub mod list;
pub mod notice;
pub mod order;
pub mod paths;
pub mod row;
pub mod state;
pub mod task;
pub mod undo;

// Internal to the core: `pub` and hidden, since nothing else keeps the
// compiler from calling them dead until part B uses them.
#[doc(hidden)]
pub mod locks;
#[doc(hidden)]
pub mod session;

#[cfg(any(test, feature = "testing"))]
pub mod testing;

mod accounts;
mod door_impl;
mod items;
mod lifecycle;
mod queries;
mod reader;
mod reading;
mod saving;
mod scheduler;
mod tags_folders;
mod undoing;
#[cfg(test)]
mod undoing_phone;

/// What the tests of the outbox use of the facade: the steps that the commands
/// leave for the undo, and the undo of a step.
#[cfg(test)]
pub(crate) mod steps {
    pub(crate) use super::items::{queue_like, queue_move, queue_tag, queue_untag};
    pub(crate) use super::undoing::undo_outcome;
}

use std::io;

use crate::content::ContentError;
use crate::instapaper::ApiError;
use crate::library::LibraryError;
use crate::reader::ReaderError;
use crate::secrets::SecretError;
use crate::sync::SyncError;

pub use self::app::{AppCore, Core};
pub use self::door::Door;
pub use self::events::{Event, Events};
pub use self::reader::ReaderDoor;
pub use self::task::{Attempt, Task};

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
    /// The switch "Sync with Instapaper" is off, and the command needs it on
    /// (`sync_now`). A command on an article that lives on Instapaper does not
    /// fail for this: it is queued (DEC-056).
    #[error("the sync with Instapaper is off")]
    SyncOff,
    /// The core is closed (or closing): nothing more is accepted, and what
    /// was running did not finish. Also what a work that panicked answers.
    #[error("the core is closed")]
    Closed,
    #[error(transparent)]
    Library(#[from] LibraryError),
    #[error(transparent)]
    Api(#[from] ApiError),
    #[error(transparent)]
    Content(#[from] ContentError),
    #[error(transparent)]
    Secret(#[from] SecretError),
    /// What only the reader has: an address that is not its own, an article
    /// that cannot be made into a page, a file that is not a font, a part not
    /// built yet. Its library and file errors arrive as `Library` and `Io`
    /// (`From<ReaderError>` unwraps them, as `From<SyncError>` does).
    #[error(transparent)]
    Reader(ReaderError),
}

impl From<ReaderError> for FacadeError {
    fn from(error: ReaderError) -> Self {
        match error {
            ReaderError::Library(error) => Self::Library(error),
            ReaderError::Io(kind) => Self::Io(kind),
            other => Self::Reader(other),
        }
    }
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
