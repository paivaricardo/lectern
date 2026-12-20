// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Look Up (TAR-090: the skeleton, with no body yet): the
//! popover with an `AdwInlineViewSwitcher` and an `AdwViewStack`, the
//! dictionary and Wikipedia tabs, with Loading, Found, Not Found and Offline
//! (`design/spec/reader.md`, "Look Up").
//!
//! Its public entry is [`attach`], which the article column calls once. It
//! reads the [`crate::selection::SelectionState`] that the selection bar fills,
//! and asks the core for the words (the network is the core's, never this
//! folder's).

use crate::reader::Column;

/// Hangs Look Up on the article column. Empty for now.
pub fn attach(_column: &Column) {}
