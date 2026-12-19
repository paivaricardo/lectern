// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Main Menu (TAR-065): the three styles, Sync Now, Preferences, Keyboard
//! Shortcuts and About Lectern (`shell.md`, "Menus"). The button hangs in the
//! header of the list, which gives it its place and opens it with F10, and
//! knows nothing more of it.

use relm4::gtk;

use crate::actions::catalog::Id;

/// The button, with its menu.
pub fn button() -> gtk::MenuButton {
    let button = gtk::MenuButton::new();
    if let Some(icon) = Id::MainMenu.icon(false) {
        button.set_icon_name(icon);
    }
    Id::MainMenu.set_tooltip(&button, false);
    button
}
