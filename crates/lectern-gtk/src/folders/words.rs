// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The words of the folders screen: its toasts, the dialogs and the popover.
//! The sentence of an error is `core::words`', not written here.
//!
//! A name of a folder comes from outside and goes in with `replace`, never
//! into markup: every toast is made with `use-markup` off.

use gettextrs::gettext;

/// Where an article went, for the toast that says it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place<'a> {
    Inbox,
    Archive,
    /// With the name that the folder has now.
    Folder(&'a str),
}

/// The toast of a move (`shell.md`, "One place at a time"). Archive is the
/// toast of the Archive action, in the same words.
pub fn moved(place: Place<'_>) -> String {
    match place {
        Place::Inbox => gettext("Article moved to Inbox"),
        Place::Archive => gettext("Article archived"),
        Place::Folder(name) => gettext("Article moved to {}").replace("{}", name),
    }
}

/// The toast of Delete Folder.
pub fn deleted(name: &str) -> String {
    gettext("Folder {} deleted").replace("{}", name)
}

pub fn new_folder_title() -> String {
    gettext("New Folder")
}

pub fn rename_folder_title() -> String {
    gettext("Rename Folder")
}

pub fn create() -> String {
    gettext("Create")
}

pub fn rename() -> String {
    gettext("Rename")
}

pub fn cancel() -> String {
    gettext("Cancel")
}

/// The accessible name of the field of the dialogs.
pub fn name_field() -> String {
    gettext("Name")
}

/// The heading of the popover of Move to Folder….
pub fn move_title() -> String {
    gettext("Move to Folder")
}

pub fn inbox() -> String {
    gettext("Inbox")
}

/// Why some folders are not in the list (`shell.md`, "Folders").
pub fn why_left_out() -> String {
    gettext("This article is on Instapaper, so it goes only into the folders there.")
}

/// A name that another folder has: the words are for a folder, where the
/// error is known to be about one.
pub fn exists() -> String {
    gettext("A folder with that name already exists.")
}

pub fn search_placeholder() -> String {
    gettext("Search Folders")
}

pub fn nothing_found() -> String {
    gettext("No folder matches")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_that_exists_is_said_as_a_folder() {
        assert_eq!(exists(), "A folder with that name already exists.");
    }

    #[test]
    fn a_move_says_where_the_article_went_in_the_words_of_the_spec() {
        assert_eq!(moved(Place::Inbox), "Article moved to Inbox");
        assert_eq!(moved(Place::Archive), "Article archived");
        assert_eq!(
            moved(Place::Folder("Long Reads")),
            "Article moved to Long Reads"
        );
    }

    #[test]
    fn a_name_that_looks_like_markup_or_a_placeholder_goes_in_as_it_is() {
        let name = "<b>{}</b> & “more”";
        assert_eq!(
            moved(Place::Folder(name)),
            format!("Article moved to {name}")
        );
        assert_eq!(deleted(name), format!("Folder {name} deleted"));
    }
}
