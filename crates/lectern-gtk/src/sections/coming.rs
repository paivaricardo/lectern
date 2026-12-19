// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The page of the three areas of later stages (TAR-066): Discover, My
//! Documents and Books. It shows in the pane of the list, which puts it there
//! when the area changes; the reader stays the quiet empty page.

use gettextrs::gettext;
use relm4::adw;

use crate::contract::Area;

/// The page of `area`, which has no screen yet.
pub fn page(_area: Area) -> adw::StatusPage {
    adw::StatusPage::builder()
        .title(gettext("Coming Later"))
        .build()
}
