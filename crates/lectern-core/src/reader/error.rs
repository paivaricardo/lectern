// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! [`ReaderError`]: why a part of the reader failed.
//!
//! One flat enum for the whole module, as [`FacadeError`] is for the door: a
//! cause has one variant, wherever it comes from. It holds no text for the
//! user (the interface words each variant) and no value of the user's: no
//! address, no word, no path, no title.
//!
//! [`FacadeError`]: crate::facade::FacadeError

use std::io;
use std::time::Duration;

use crate::library::LibraryError;

/// Why a part of the reader failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ReaderError {
    /// The function exists, with its final signature, and its body is still to
    /// be written (TAR-088 declares the contract, TAR-091 to TAR-095 write the
    /// bodies). Nothing panics: a part not built yet answers this.
    #[error("this part of the reader is not built yet")]
    NotBuilt,
    /// Not an address that the reader serves: another scheme, another host, a
    /// path that no route has, or an id that is not a number (TAR-083, part 2,
    /// question 9).
    #[error("not an address of the reader")]
    Address,
    /// The article could not be made into a page: the conversion failed, or it
    /// panicked and `catch_unwind` caught it (TAR-083, "the generator").
    #[error("the article could not be made into a page")]
    Page,
    /// A formula that the closed list of `MathML` does not let through, or that
    /// the converter cannot read: the page shows its source as text (TAR-083,
    /// "the generator").
    #[error("the formula cannot be shown")]
    Formula,
    /// A file that is not a font the reader can use: not TTF, OTF or WOFF2, or
    /// damaged (TAR-085, question 5). One that is too big is
    /// [`FontTooLarge`](Self::FontTooLarge).
    #[error("the file is not a font the reader can use")]
    Font,
    /// A file or a folder of the reader could not be read or written.
    #[error("a file of the reader could not be used ({0})")]
    Io(io::ErrorKind),
    /// Wikimedia sent an answer that does not read as the route's: a page that
    /// is not the one the parser knows, or a body that is not what it should be
    /// (TAR-086, question 5). Offline and "not found" are not errors: they are
    /// [`LookupState`](super::lookup::LookupState). Something that Wikimedia
    /// says to wait for (`429`, `503`) is [`Busy`](Self::Busy).
    #[error("the dictionary did not answer as expected")]
    Lookup,
    /// Wikimedia asked to wait (`429`, `5xx`), or the client is still waiting
    /// for what an earlier answer said: `retry_after` is what `Retry-After`
    /// said, when it said (TAR-086, questions 5 and 7; DEC-070). The screen has
    /// a text of its own for it.
    #[error("the dictionary asks to wait")]
    Busy { retry_after: Option<Duration> },
    /// The selected text cannot be used: it is empty, or longer than a quote or
    /// a look-up may be (TAR-095).
    #[error("the selection cannot be used")]
    Selection,
    /// A font file whose name, or whose family, is one of a font that is
    /// already there, shipped or imported (TAR-093).
    #[error("a font with this name is already there")]
    FontDuplicate,
    /// A font file past the limit of size (TAR-085, question 5).
    #[error("the font file is too big")]
    FontTooLarge,
    /// The library failed.
    #[error(transparent)]
    Library(#[from] LibraryError),
}
