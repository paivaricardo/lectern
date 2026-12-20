// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Find in Article (TAR-090: the skeleton, with no body yet): the
//! second top bar, a `GtkSearchBar` with an entry that holds the count, and the
//! two linked buttons for the next and the previous match
//! (`design/spec/reader.md`, "Find in article").
//!
//! Its public entry is [`attach`], which the article column calls once. The
//! actions that open it and move through the matches are in
//! [`crate::actions::reader`].

use crate::reader::Column;

/// Hangs the find bar on the article column. Empty for now.
pub fn attach(_column: &Column) {}
