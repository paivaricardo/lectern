// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! "Copy Quote": a Markdown quote of the selection, with the author, the title
//! and the link. Written by TAR-095.
//!
//! The form is in `design/spec/reader.md`, "Selection bar and context menu":
//!
//! ```text
//! > A good reading stand is a kind of silence you can put in a room.
//!
//! Ines Carvalho, [In Praise of the Reading Stand](https://example.org/reading-stand)
//! ```

use super::ReaderError;
use crate::library::types::Item;

/// The quote of `selection`, in plain text, from the article `item`. Written
/// by TAR-095.
pub fn quote(selection: &str, item: &Item) -> Result<String, ReaderError> {
    let _ = (selection, item);
    Err(ReaderError::NotBuilt)
}
