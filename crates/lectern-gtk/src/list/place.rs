// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The place of a result, at the end of its row (TAR-068; `shell.md`, "The
//! search"): the folder's icon and its name, or the Archive's icon and
//! "Archive". An article in Inbox says nothing. It is only in the results of a
//! search of the whole library, where the row needs it to tell where the
//! article is; anywhere else the section already says.
//!
//! The name of a folder comes from outside: it is text, never markup.

use gettextrs::gettext;
use lectern_core::facade::input::Destination;
use lectern_core::facade::row::Row;
use relm4::gtk;

use gtk::prelude::*;

/// How many tags a row names before "+N" when it names its place too.
pub const TAGS_WITH_PLACE: usize = 1;

/// The icon and the name of a place.
#[derive(Clone)]
pub struct Place {
    root: gtk::Box,
    icon: gtk::Image,
    name: gtk::Label,
}

impl Place {
    pub fn build() -> Self {
        let icon = gtk::Image::builder().pixel_size(12).build();
        let name = gtk::Label::builder()
            .xalign(0.0)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .max_width_chars(16)
            .css_classes(["caption", "search-place-name"])
            .build();
        let root = gtk::Box::builder()
            .spacing(4)
            .css_classes(["search-place", "dim-label"])
            .visible(false)
            .build();
        root.append(&icon);
        root.append(&name);
        Self { root, icon, name }
    }

    pub fn widget(&self) -> &gtk::Box {
        &self.root
    }

    /// What `row` says of its place when the list names places: the words, or
    /// `None` for an article in Inbox and for a list that does not name them.
    pub fn of(row: &Row, names: bool) -> Option<(&'static str, String)> {
        if !names {
            return None;
        }
        match row.place() {
            Destination::Inbox => None,
            Destination::Archive => Some(("box-symbolic", gettext("Archive"))),
            Destination::Folder(_) => {
                Some(("folder-symbolic", row.folder.clone().unwrap_or_default()))
            }
        }
    }

    /// What a screen reader says of it, when it is shown.
    pub fn words(&self) -> Option<String> {
        self.root
            .is_visible()
            .then(|| self.name.label().to_string())
    }

    /// Shows the place, or hides it.
    pub fn show(&self, place: Option<&(&'static str, String)>) {
        self.root.set_visible(place.is_some());
        if let Some((icon, name)) = place {
            self.icon.set_icon_name(Some(icon));
            self.name.set_label(name);
        }
    }
}
