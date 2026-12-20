// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the list says when a section has no article (`shell.md`, "Empty
//! states"). Every one says what to do next. A library with no article at all
//! is "Nothing to Read Yet"; an Inbox that was read to the end is a small
//! victory, not an absence.
//!
//! Which one it is depends on what the core knows of the library, not on what
//! the list holds: [`Facts`] are read from the sidebar's counts.

use gettextrs::gettext;
use lectern_core::facade::row::Sidebar;
use lectern_core::library::types::{Residence, View};
use relm4::{adw, gtk};

use gtk::prelude::*;

use crate::actions::catalog::Id;

/// What the core says of the library, for the header and the empty state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Facts {
    /// How many articles the section has.
    pub here: u64,
    /// The library has no article at all, in To Read.
    pub library_empty: bool,
    /// The section is a folder that is only in Lectern.
    pub local_folder: bool,
}

impl Facts {
    /// What `sidebar` says of `view`.
    pub fn of(sidebar: &Sidebar, view: View) -> Self {
        let folders: u64 = sidebar.folders.iter().map(|entry| entry.items).sum();
        let here = match view {
            View::Inbox => sidebar.inbox,
            View::Liked => sidebar.favorites,
            View::Archive => sidebar.archive,
            View::Folder(folder) => sidebar
                .folders
                .iter()
                .find(|entry| entry.folder.id == folder)
                .map_or(0, |entry| entry.items),
            View::Tag(_) => sidebar
                .open_tag
                .as_ref()
                .map_or(0, |tag| u64::from(tag.items)),
        };
        let local_folder = matches!(view, View::Folder(folder) if sidebar
            .folders
            .iter()
            .any(|entry| entry.folder.id == folder && entry.folder.residence == Residence::Local));
        Self {
            here,
            library_empty: sidebar.inbox + sidebar.archive + folders == 0,
            local_folder,
        }
    }
}

/// A state of an empty section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Empty {
    /// The library has nothing: save an article, or connect the account (the
    /// button is left out when it is).
    FirstRun {
        connected: bool,
    },
    /// Inbox, read to the end.
    CaughtUp,
    NoFavorites,
    Archive,
    /// A folder; the note on Instapaper only with an account.
    Folder {
        name: String,
        only_here_note: bool,
    },
    Tag {
        name: String,
    },
}

impl Empty {
    /// The state of `view`, called `name` in the sidebar, when it has no row.
    pub fn of(view: View, name: &str, facts: &Facts, connected: bool) -> Self {
        match view {
            View::Inbox if facts.library_empty => Self::FirstRun { connected },
            View::Inbox => Self::CaughtUp,
            View::Liked => Self::NoFavorites,
            View::Archive => Self::Archive,
            View::Folder(_) => Self::Folder {
                name: name.to_owned(),
                only_here_note: facts.local_folder && connected,
            },
            View::Tag(_) => Self::Tag {
                name: name.to_owned(),
            },
        }
    }

    /// The compact status page of the state.
    pub fn page(&self) -> adw::StatusPage {
        let (icon, title, description) = match self {
            Self::FirstRun { .. } => (
                "user-bookmarks-symbolic",
                gettext("Nothing to Read Yet"),
                gettext("Save articles from the web to read them here, even offline."),
            ),
            Self::CaughtUp => (
                "object-select-symbolic",
                gettext("All Caught Up"),
                gettext(
                    "Every article in Inbox has been read or put away. The next one you save appears here.",
                ),
            ),
            Self::NoFavorites => (
                "starred-symbolic",
                gettext("No Favorites Yet"),
                gettext(
                    "Mark an article with the star, or press L, and it appears here, wherever it is kept.",
                ),
            ),
            Self::Archive => (
                "box-symbolic",
                gettext("The Archive Is Empty"),
                gettext(
                    "Archive an article when you are done with it, and it is kept here, out of the way.",
                ),
            ),
            Self::Folder {
                name,
                only_here_note,
            } => {
                let mut description =
                    gettext("Move articles here from their menu, or drag them onto the folder.");
                if *only_here_note {
                    description.push(' ');
                    description.push_str(&gettext(
                        "It is only in Lectern, so articles on Instapaper cannot go in.",
                    ));
                }
                (
                    "folder-symbolic",
                    gettext("{} Is Empty").replace("{}", name),
                    description,
                )
            }
            Self::Tag { name } => (
                "tag-symbolic",
                gettext("No Articles Tagged “{}”").replace("{}", name),
                gettext(
                    "Add the tag to an article with Edit Tags, or press T, and the article appears here.",
                ),
            ),
        };
        let page = adw::StatusPage::builder()
            .icon_name(icon)
            .title(title)
            .description(description)
            .css_classes(["compact", "list-empty"])
            .vexpand(true)
            .build();
        if let Self::FirstRun { connected } = self {
            page.set_child(Some(&actions(*connected)));
        }
        page
    }
}

/// Save an Article…, and Connect Instapaper… when there is no account. The
/// buttons fire the app's actions: the window answers them.
fn actions(connected: bool) -> gtk::Box {
    let buttons = gtk::Box::new(gtk::Orientation::Vertical, 12);
    buttons.set_halign(gtk::Align::Center);
    let save = gtk::Button::with_label(&Id::SaveArticle.label());
    save.set_action_name(Some(&Id::SaveArticle.detailed_name()));
    save.add_css_class("suggested-action");
    save.add_css_class("pill");
    buttons.append(&save);
    if !connected {
        let connect = gtk::Button::with_label(&Id::ConnectInstapaper.label());
        connect.set_action_name(Some(&Id::ConnectInstapaper.detailed_name()));
        connect.add_css_class("flat");
        connect.add_css_class("accent");
        buttons.append(&connect);
    }
    buttons
}
