// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the toast says about the answer of a save. Pure: the words and the
//! button come from what the core answered (`Saved`), never from what the
//! screen supposed when the person pressed Save.

use gettextrs::gettext;
use lectern_core::facade::answer::Saved;
use lectern_core::facade::input::Destination;
use lectern_core::facade::row::Placed;
use lectern_core::library::types::Residence;

use crate::contract::{view_of, Notice};

/// The toast of a save.
///
/// - A new article on Instapaper's side: "Article saved", with Undo.
/// - A new article that lives only here (the person chose "Save Only in
///   Lectern", or there is no account, or the switch is off): "Article saved
///   in Lectern", with Undo. The core says which, in `residence`.
/// - An address that was already there is not moved: "Already in ...", with
///   Show, which goes to the article in the section it is in.
pub fn of(saved: &Saved) -> Notice {
    match saved {
        Saved::New {
            undo, residence, ..
        } => {
            let text = match residence {
                Residence::Instapaper => gettext("Article saved"),
                Residence::Local => gettext("Article saved in Lectern"),
            };
            Notice::with_undo(text, *undo)
        }
        Saved::Already { item, place } => {
            Notice::with_show(already(place), *item, view_of(place.destination))
        }
    }
}

/// "Already in Inbox", "Already in the Archive" or "Already in Long Reads".
fn already(place: &Placed) -> String {
    match place.destination {
        Destination::Inbox => gettext("Already in Inbox"),
        Destination::Archive => gettext("Already in the Archive"),
        // A folder always comes with its title; a library that lost it is
        // still told where the article is.
        Destination::Folder(_) => match &place.folder {
            Some(title) => gettext("Already in {}").replace("{}", title),
            None => gettext("Already in a folder"),
        },
    }
}
