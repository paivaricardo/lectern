// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The progress that a row of the list shows (TAR-090: the skeleton, with no
//! body yet): the ring of a started article, which follows the progress as the
//! reader writes it (`design/spec/reader.md`, "Progress").
//!
//! A row is recycled: the list binds it to another article, and again to the
//! same one when the progress changes. So the ring is a widget that the row
//! builds once and sets at every bind, not one that is made for a value.

use relm4::gtk::{self, prelude::*};

/// The ring of a row, an empty one for now.
#[derive(Debug, Clone)]
pub struct Ring {
    widget: gtk::Widget,
}

impl Ring {
    /// Builds the ring, hidden until it is set to a value.
    pub fn new() -> Self {
        Self {
            widget: gtk::Box::default().upcast(),
        }
    }

    /// The widget, for the row to put in its tree.
    pub fn widget(&self) -> &gtk::Widget {
        &self.widget
    }

    /// Sets the share read of the article that the row is bound to (0 to 1), or
    /// `None` for one that is not started or is finished, which hides the ring.
    /// Called at every bind, with whatever the row shows then. Empty for now.
    pub fn set(&self, _value: Option<f64>) {}
}

impl Default for Ring {
    fn default() -> Self {
        Self::new()
    }
}
