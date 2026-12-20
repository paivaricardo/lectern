// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The page of the three areas of later stages (TAR-066): Discover, My
//! Documents and Books. It shows in the pane of the list, which puts it there
//! when the area changes; the reader stays the quiet empty page.
//!
//! It says what the area is for and that it comes in a later version, and it
//! has no button: there is nothing to press yet (DEC-063).

use gettextrs::gettext;
use relm4::adw;
use relm4::gtk::prelude::WidgetExt;

use crate::contract::Area;

/// The page of `area`, which has no screen yet. For To Read, which has one,
/// it is an empty page.
pub fn page(area: Area) -> adw::StatusPage {
    let (icon, what) = match area {
        Area::Discover => (
            "compass-symbolic",
            gettext("Follow the sites you like and go through their new stories in one place."),
        ),
        Area::Documents => (
            "text-x-generic-symbolic",
            gettext("Read your own files, folders and bookmarks here, next to your articles."),
        ),
        Area::Books => (
            "book-symbolic",
            gettext("Keep your books and read them with the same care as your articles."),
        ),
        Area::ToRead => return adw::StatusPage::new(),
    };
    let page = adw::StatusPage::builder()
        .icon_name(icon)
        .title(gettext("Coming in a Later Version"))
        .description(what)
        .build();
    // The compact page, as every empty state of the list.
    page.add_css_class("compact");
    page
}

#[cfg(test)]
mod tests {
    use relm4::gtk;

    use super::*;
    use crate::testing::display::start_application;
    use crate::testing::widget_inspection::find_all_descendants_by_type;

    #[gtk::test]
    fn each_future_area_says_what_it_is_for_and_has_no_button() {
        start_application();
        let mut descriptions = Vec::new();
        for area in [Area::Discover, Area::Documents, Area::Books] {
            let page = page(area);

            assert_eq!(page.title(), "Coming in a Later Version");
            assert!(page.has_css_class("compact"));
            assert!(page.child().is_none(), "no button, no custom child");
            let buttons: Vec<gtk::Button> = find_all_descendants_by_type(&page);
            assert!(buttons.is_empty(), "{area:?} has nothing to press");
            descriptions.push(page.description().unwrap_or_default().to_string());
        }
        descriptions.sort();
        descriptions.dedup();
        assert_eq!(descriptions.len(), 3, "each area says its own purpose");
    }
}
