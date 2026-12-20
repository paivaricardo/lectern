// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The context menu of a row (`shell.md`, "Folders"). `AdwSidebar` has one
//! `menu-model` for all its items and tells which one opened it, so the menu
//! is made again for each row, in `setup-menu`. The items are the actions of
//! the catalog, which the window installs and the screens `folders` and `tags`
//! answer: this file only says which of them a row has.

use gettextrs::gettext;
use relm4::gtk::gio;

use super::plan::{Kind, Row};
use crate::actions::catalog::Id;

/// Puts in `menu` what the menu of `row` holds, and nothing else: a row that
/// has no menu leaves it empty.
///
/// - A folder starts with a title that says where it lives, once an account is
///   connected: "On Instapaper" or "Only in Lectern". It explains why only one
///   has Rename Folder…, which is absent from the other and not insensitive,
///   since nothing the reader does could turn it on.
/// - Move Up and Move Down come after it, in a section of their own; the
///   folders screen makes them insensitive at the ends.
/// - Delete Folder comes last, apart from the rest.
/// - A tag has Rename Tag….
pub fn fill(menu: &gio::Menu, row: &Row, connected: bool) {
    menu.remove_all();
    match row.kind {
        Kind::Folder { only_here } => {
            let title = connected.then(|| {
                if only_here {
                    gettext("Only in Lectern")
                } else {
                    gettext("On Instapaper")
                }
            });
            let first = gio::Menu::new();
            let order = gio::Menu::new();
            order.append_item(&Id::MoveUp.menu_item());
            order.append_item(&Id::MoveDown.menu_item());
            let delete = Id::DeleteFolder.menu_item();
            if only_here {
                first.append_item(&Id::RenameFolder.menu_item());
                menu.append_section(title.as_deref(), &first);
                menu.append_section(None, &order);
                let last = gio::Menu::new();
                last.append_item(&delete);
                menu.append_section(None, &last);
            } else {
                // The title, the order and Delete Folder, as drawn.
                menu.append_section(title.as_deref(), &order);
                first.append_item(&delete);
                menu.append_section(None, &first);
            }
        }
        Kind::Tag => {
            let section = gio::Menu::new();
            section.append_item(&Id::RenameTag.menu_item());
            menu.append_section(None, &section);
        }
        Kind::Section | Kind::ShowAll | Kind::NewFolder => {}
    }
}

/// What the menu holds, as the detailed names of its actions, with the title of
/// a section in front of it and a dash between sections: for the tests.
#[cfg(test)]
pub fn describe(menu: &gio::Menu) -> Vec<String> {
    use gio::prelude::*;

    let mut seen = Vec::new();
    for position in 0..menu.n_items() {
        let label = menu
            .item_attribute_value(position, "label", None)
            .and_then(|value| value.get::<String>());
        if let Some(section) = menu.item_link(position, "section") {
            if let Some(label) = label {
                seen.push(format!("# {label}"));
            }
            for item in 0..section.n_items() {
                seen.push(
                    section
                        .item_attribute_value(item, "action", None)
                        .and_then(|value| value.get::<String>())
                        .unwrap_or_default(),
                );
            }
            seen.push("---".to_owned());
        }
    }
    seen.pop();
    seen
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::INBOX;
    use crate::sections::plan::Target;

    fn row(kind: Kind) -> Row {
        Row {
            target: Target::View(INBOX),
            kind,
            title: "A name".to_owned(),
            icon: None,
            count: 0,
            cloud: false,
        }
    }

    fn menu_of(kind: Kind, connected: bool) -> Vec<String> {
        let menu = gio::Menu::new();
        // Whatever was there before goes: one menu serves every row.
        menu.append(Some("Left over"), Some("win.left-over"));
        fill(&menu, &row(kind), connected);
        describe(&menu)
    }

    #[test]
    fn a_folder_on_instapaper_has_only_delete_and_says_where_it_lives() {
        assert_eq!(
            menu_of(Kind::Folder { only_here: false }, true),
            [
                "# On Instapaper",
                "win.move-up",
                "win.move-down",
                "---",
                "win.delete-folder"
            ]
        );
    }

    #[test]
    fn a_folder_only_in_lectern_can_be_renamed_and_says_so() {
        assert_eq!(
            menu_of(Kind::Folder { only_here: true }, true),
            [
                "# Only in Lectern",
                "win.rename-folder",
                "---",
                "win.move-up",
                "win.move-down",
                "---",
                "win.delete-folder"
            ]
        );
    }

    #[test]
    fn without_an_account_there_is_no_title_since_nothing_is_marked() {
        assert_eq!(
            menu_of(Kind::Folder { only_here: true }, false),
            [
                "win.rename-folder",
                "---",
                "win.move-up",
                "win.move-down",
                "---",
                "win.delete-folder"
            ]
        );
        assert_eq!(
            menu_of(Kind::Folder { only_here: false }, false),
            ["win.move-up", "win.move-down", "---", "win.delete-folder"]
        );
    }

    #[test]
    fn a_tag_can_be_renamed() {
        assert_eq!(menu_of(Kind::Tag, true), ["win.rename-tag"]);
    }

    #[test]
    fn the_sections_and_show_all_tags_have_no_menu() {
        assert!(menu_of(Kind::Section, true).is_empty());
        assert!(menu_of(Kind::ShowAll, true).is_empty());
    }
}
