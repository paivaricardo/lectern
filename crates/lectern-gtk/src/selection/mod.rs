// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The selection bar (TAR-090: the skeleton, with no body yet):
//! the popover that points at the selected text, with the five highlight
//! colors, Highlight, Add Note, Look Up, Copy and Copy Quote
//! (`design/spec/annotations.md`, "Selection bar").
//!
//! Its public entry is [`attach`], which the article column calls once. The
//! bar fills a [`SelectionState`] when the page says that the selection
//! changed, and the Look Up popover ([`crate::lookup`]) reads it.

use relm4::gtk::gdk;

use crate::reader::Column;

/// What the page says about the text that is selected, in the page's own
/// coordinates: the selection bar fills it and Look Up and Search the Web read
/// it. An empty selection is no state at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectionState {
    /// The selected text, as the page gives it.
    pub text: String,
    /// Where the selection is on the page, in pixels of the page's widget: the
    /// popovers point at it.
    pub rect: gdk::Rectangle,
    /// The language of the passage (a BCP 47 tag such as `pt-BR`), from the
    /// article, when it says one. Look Up chooses its dictionary by it.
    pub language: Option<String>,
}

/// Hangs the selection bar on the article column. Empty for now.
pub fn attach(_column: &Column) {}
