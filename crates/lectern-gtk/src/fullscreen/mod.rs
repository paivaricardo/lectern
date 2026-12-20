// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Fullscreen (TAR-090: the skeleton, with no body yet): F11 gives
//! the whole screen to the article, the bars slide away and come back with the
//! pointer, and Leave Fullscreen takes the place of the window buttons
//! (`design/spec/reader.md`, "Fullscreen").
//!
//! It acts in two places, so it has two hooks: [`attach`] on the article column
//! (the bars, the header's button, the progress line at the top edge) and
//! [`attach_window`] on the window (the sidebar and the list that go away, and
//! the window's own fullscreen).

use crate::reader::Column;
use crate::window::frame::Frame;

/// Hangs what fullscreen needs on the article column. Empty for now.
pub fn attach(_column: &Column) {}

/// Hangs what fullscreen needs on the window. Empty for now.
pub fn attach_window(_frame: &Frame) {}
