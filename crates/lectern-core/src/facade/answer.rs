// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the commands and queries of the article answer, apart from the rows.

use super::row::Placed;
use super::undo::UndoId;
use crate::library::search::Results;
use crate::library::types::{ItemId, Residence};

/// What a save of a URL, or an upload of a file, came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Saved {
    /// A new article is in To Read.
    New {
        item: ItemId,
        /// Takes the article out again (the toast's Undo): if it may have been
        /// on Instapaper before, the undo leaves it ([`UndoOutcome::Kept`]).
        ///
        /// [`UndoOutcome::Kept`]: super::undo::UndoOutcome::Kept
        undo: UndoId,
        /// Where it lives: [`Residence::Instapaper`] when it will go there,
        /// [`Residence::Local`] when it stays in Lectern, whether the user
        /// chose so or there was no account, or the switch was off.
        residence: Residence,
    },
    /// An article with this address was already in the library: nothing
    /// changed, and the screen says where it is ("Already in Work") and offers
    /// to open it. The title of the folder comes with the place, so that the
    /// screen asks for nothing more.
    Already { item: ItemId, place: Placed },
}

/// The result of a search: the articles it found, the best first, as they were
/// when it ran. Ask for pages of it with `Core::search_page`.
///
/// It holds the ids, not the rows: a page is read when it is asked for, so an
/// article that was deleted meanwhile is missing from its page, and one that
/// came in is not here until the next search.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Search {
    results: Results,
}

impl Search {
    /// What a search of the library found.
    pub fn new(results: Results) -> Self {
        Self { results }
    }

    /// How many articles it found.
    pub fn count(&self) -> usize {
        self.results.count()
    }

    /// The results of the library, to read a page.
    pub fn results(&self) -> &Results {
        &self.results
    }
}
