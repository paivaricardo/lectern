// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The progress line (TAR-090: the skeleton, with no body yet): a
//! 2 px `GtkProgressBar` at the bottom edge of the header, or at the top edge
//! of the window while fullscreen hides the header, and the words under the
//! title ("5 min read", "3 min left", "Finished", "Page 2 of 6")
//! (`design/spec/reader.md`, "Progress").
//!
//! The numbers themselves are `crate::article::progress`'s, with no widget.

use super::Column;

/// Hangs the progress line on the article column. Empty for now.
pub fn attach(_column: &Column) {}
