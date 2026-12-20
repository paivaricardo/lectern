// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the Move to Folder… popover lists, as plain values (no GTK): Inbox and
//! the folders that can take the article, in order, with the place where it is
//! checked; and whether the line that says why some are left out and the search
//! are shown (`shell.md`, "Folders").

use lectern_core::facade::row::MoveChoices;

use crate::contract::Destination;

/// With more folders than this the popover has a search at the top.
pub const SEARCH_ABOVE: usize = 8;

/// One line of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub to: Destination,
    /// Inbox is the translated word; a folder, its name as the core has it.
    pub title: String,
    /// The article is here now: the line is checked, and choosing it changes
    /// nothing. On an archived article none is.
    pub here: bool,
}

/// The whole list.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Shape {
    pub choices: Vec<Choice>,
    /// Some folders cannot take the article, and are left out: a line says why.
    pub left_out: bool,
    /// Enough folders to need a search.
    pub search: bool,
}

/// Inbox first, then the folders that take the article, in the core's order.
/// The folders that cannot are left out, as the spec says, and not shown
/// insensitive (the core marks them for a screen that would).
pub fn shape(choices: &MoveChoices, inbox: &str) -> Shape {
    let mut lines = vec![Choice {
        to: Destination::Inbox,
        title: inbox.to_owned(),
        here: choices.current == Destination::Inbox,
    }];
    let mut left_out = false;
    let mut folders = 0;
    for choice in &choices.folders {
        if !choice.accepts {
            left_out = true;
            continue;
        }
        folders += 1;
        let to = Destination::Folder(choice.folder.id);
        lines.push(Choice {
            to,
            title: choice.folder.title.clone(),
            here: choices.current == to,
        });
    }
    Shape {
        choices: lines,
        left_out,
        search: folders > SEARCH_ABOVE,
    }
}

/// Whether a line with this title stays when `typed` is in the search: the case
/// ignored in every alphabet, and the blanks around the text. Nothing typed
/// keeps every line.
pub fn matches(title: &str, typed: &str) -> bool {
    let typed = typed.trim();
    typed.is_empty() || title.to_lowercase().contains(&typed.to_lowercase())
}

#[cfg(test)]
mod tests {
    use lectern_core::facade::row::FolderChoice;
    use lectern_core::library::types::{Folder, Residence};

    use super::*;
    use crate::contract::FolderId;

    fn folder(id: i64, title: &str, accepts: bool) -> FolderChoice {
        FolderChoice {
            folder: Folder {
                id: FolderId(id),
                residence: if accepts {
                    Residence::Instapaper
                } else {
                    Residence::Local
                },
                remote_id: None,
                title: title.to_owned(),
                position: id,
            },
            accepts,
        }
    }

    fn many(count: i64) -> Vec<FolderChoice> {
        (1..=count)
            .map(|id| folder(id, &format!("Folder {id}"), true))
            .collect()
    }

    fn titles(shape: &Shape) -> Vec<&str> {
        shape.choices.iter().map(|c| c.title.as_str()).collect()
    }

    #[test]
    fn inbox_comes_first_and_then_the_folders_in_the_cores_order() {
        let shape = shape(
            &MoveChoices {
                current: Destination::Inbox,
                folders: vec![folder(2, "Cooking", true), folder(1, "Long Reads", true)],
            },
            "Inbox",
        );

        assert_eq!(titles(&shape), ["Inbox", "Cooking", "Long Reads"]);
    }

    #[test]
    fn the_folders_that_cannot_take_the_article_are_left_out_and_the_line_says_why() {
        let shape = shape(
            &MoveChoices {
                current: Destination::Inbox,
                folders: vec![folder(1, "Long Reads", true), folder(2, "Someday", false)],
            },
            "Inbox",
        );

        assert_eq!(titles(&shape), ["Inbox", "Long Reads"]);
        assert!(shape.left_out);
    }

    #[test]
    fn when_every_folder_takes_it_there_is_no_line_about_the_others() {
        let shape = shape(
            &MoveChoices {
                current: Destination::Inbox,
                folders: many(3),
            },
            "Inbox",
        );

        assert!(!shape.left_out);
    }

    #[test]
    fn the_place_where_the_article_is_is_checked_and_only_it() {
        let in_inbox = shape(
            &MoveChoices {
                current: Destination::Inbox,
                folders: many(2),
            },
            "Inbox",
        );
        let in_folder = shape(
            &MoveChoices {
                current: Destination::Folder(FolderId(2)),
                folders: many(2),
            },
            "Inbox",
        );

        let checked =
            |shape: &Shape| -> Vec<bool> { shape.choices.iter().map(|c| c.here).collect() };
        assert_eq!(checked(&in_inbox), [true, false, false]);
        assert_eq!(checked(&in_folder), [false, false, true]);
    }

    #[test]
    fn on_an_archived_article_no_line_is_checked() {
        let shape = shape(
            &MoveChoices {
                current: Destination::Archive,
                folders: many(2),
            },
            "Inbox",
        );

        assert!(shape.choices.iter().all(|choice| !choice.here));
        assert_eq!(
            shape.choices.len(),
            3,
            "and Inbox and the folders are there"
        );
    }

    #[test]
    fn the_search_comes_with_more_than_eight_folders() {
        let search = |count| {
            shape(
                &MoveChoices {
                    current: Destination::Inbox,
                    folders: many(count),
                },
                "Inbox",
            )
            .search
        };

        assert!(!search(8));
        assert!(search(9));
    }

    #[test]
    fn folders_that_are_left_out_do_not_count_for_the_search() {
        let mut folders = many(8);
        folders.extend((9..=20).map(|id| folder(id, &format!("Local {id}"), false)));

        let shape = shape(
            &MoveChoices {
                current: Destination::Inbox,
                folders,
            },
            "Inbox",
        );

        assert!(!shape.search, "eight are listed");
        assert!(shape.left_out);
    }

    #[test]
    fn the_search_ignores_case_in_every_alphabet_and_the_blanks_around_it() {
        assert!(matches("Long Reads", "long"));
        assert!(matches("Long Reads", "  READS "));
        assert!(matches("Ação Rápida", "ação"));
        assert!(matches("ÁRVORES", "árv"));
        assert!(matches("مقالات للقراءة", "للقراءة"));
        assert!(!matches("Long Reads", "cooking"));
    }

    #[test]
    fn nothing_typed_keeps_every_line_and_a_name_with_markup_is_text() {
        assert!(matches("Anything", ""));
        assert!(matches("Anything", "   "));
        assert!(matches("<b>bold</b> & more", "<b>"));
        assert!(matches("{} and %s", "%s"));
    }
}
