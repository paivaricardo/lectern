// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Zen mode (TAR-090: the skeleton, with no body yet): nothing but
//! the text, with one small line at the bottom, the pointer hidden and the
//! Leave Zen Mode button on a tap (`design/spec/reader.md`, "Zen mode").
//!
//! It acts in two places, as fullscreen does: [`attach`] on the article column
//! (the bars, the line at the bottom, the pointer) and [`attach_window`] on the
//! window (in a normal window Zen hides the sidebar and the list as well).

use crate::reader::Column;
use crate::window::frame::Frame;

/// Hangs Zen mode on the article column. Empty for now.
pub fn attach(_column: &Column) {}

/// Hangs what Zen mode needs on the window. Empty for now.
pub fn attach_window(_frame: &Frame) {}
