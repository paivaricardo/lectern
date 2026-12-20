// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the window lends to the modules that act on more than the reader's
//! column (TAR-090): Fullscreen and Zen give the screen, or the window, to the
//! article, so they have to reach the panes around it.
//!
//! The window calls the module's window hook once, when it is built, with a
//! [`Frame`]. The module that has no body yet does nothing with it.

use std::rc::Rc;

use relm4::adw;

use super::layouts::Layouts;
use crate::reader::state::State;

/// The window and its panes.
pub struct Frame<'a> {
    /// The window: fullscreen is its, and so is the Esc that leaves it.
    pub window: &'a adw::ApplicationWindow,
    /// The arrangements, with the sidebar and the list that fullscreen hides.
    pub layouts: &'a Layouts,
    /// The reader's pane, whose bars fullscreen slides away.
    pub reader: &'a adw::ToolbarView,
    /// What is known of the article that is open, the same that the column
    /// lends (`reader::Column::state`).
    pub state: &'a Rc<State>,
}
