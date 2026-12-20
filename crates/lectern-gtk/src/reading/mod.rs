// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The reading settings popover (TAR-090: the skeleton, with no body yet): the
//! button in the header, and the popover with its pages
//! (`design/spec/reader.md`, "Reading settings").
//!
//! - [`popover`]: the popover and its main page.
//! - [`fonts_page`]: the page of the fonts, for each [`Role`].
//! - [`layout_pages`]: the pages of Text Layout and of Advanced.
//! - `font_actions`: the actions of the fonts, which TAR-105 adds, with the
//!   button of the header that opens this popover.
//!
//! Its public entry is [`attach`], which the article column calls once. The
//! same settings are in the Preferences dialog, on the Reading page
//! ([`crate::preferences`]).

pub mod font_actions;
pub mod fonts_page;
pub mod layout_pages;
pub mod popover;

#[cfg(test)]
mod fonts_tests;

use crate::reader::Column;

/// What a page of fonts chooses a font for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// The text of the article: the seven embedded fonts, System Font, Custom.
    Text,
    /// The headings: Same as Text, then the fonts of the text.
    Heading,
    /// The code: System Monospace, then the custom fonts.
    Code,
}

/// Hangs the button of the reading settings on the article column
/// ([`popover::attach`]).
pub fn attach(column: &Column) {
    popover::attach(column);
}
