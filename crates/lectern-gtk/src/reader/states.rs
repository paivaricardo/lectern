// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The pages of the reader that have no article to draw: nothing open, the
//! download that goes on, an article that is not here yet, and the three that
//! have no text to read. They are one `AdwStatusPage` that changes what it
//! says, and not a stack of pages: the scrolled area inside it is the same
//! widget for all of them, so the keyboard that is on it when J and K go from
//! one article to the next has not to move (and the window's tests, which pick
//! the first thing that takes the focus, find it again).

use gettextrs::gettext;
use relm4::{adw, gtk};

use gtk::prelude::*;

use super::Content;
use crate::actions::catalog::Id;
use crate::contract::Area;

/// The names of the pages: the name of the widget says which one shows.
pub const NOTHING: &str = "nothing";
pub const OPENING: &str = "opening";
pub const NOT_DOWNLOADED: &str = "not-downloaded";
pub const UNAVAILABLE: &str = "unavailable";
pub const DAMAGED: &str = "damaged";
pub const FAILED: &str = "failed";

/// The page, and what goes in it.
#[derive(Debug)]
pub struct States {
    pub page: adw::StatusPage,
    /// The spinner and its words.
    waiting: gtk::Box,
    open_in_browser: gtk::Button,
    download_again: gtk::Button,
    try_again: gtk::Button,
}

/// What a button of a page asks of the reader.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Press {
    DownloadAgain,
    TryAgain,
}

impl States {
    /// The page. A button that is not an action of the app calls `press`.
    pub fn new(press: impl Fn(Press) + Clone + 'static) -> Self {
        let page = adw::StatusPage::builder()
            .vexpand(true)
            .hexpand(true)
            .build();
        page.add_css_class("reader-states");

        let download_again = button(&gettext("Download Again"));
        download_again.connect_clicked({
            let press = press.clone();
            move |_| press(Press::DownloadAgain)
        });
        let try_again = button(&gettext("Try Again"));
        try_again.connect_clicked(move |_| press(Press::TryAgain));

        Self {
            page,
            waiting: opening(),
            open_in_browser: open_in_browser(),
            download_again,
            try_again,
        }
    }

    /// Shows the page of `content`, with what it says.
    pub fn show(&self, content: &Content, area: Area, list_is_empty: bool) {
        let page = &self.page;
        // Quiet: a faint icon, dimmed words, no button, so that it never
        // competes with the list (`shell.md`, "Empty states").
        let quiet = matches!(
            content,
            Content::Nothing | Content::Article(_) | Content::Downloading
        );
        if quiet {
            page.add_css_class("compact");
            page.add_css_class("reader-quiet");
        } else {
            page.remove_css_class("compact");
            page.remove_css_class("reader-quiet");
        }
        let (name, icon, title, description, child): (_, _, _, _, Option<&gtk::Widget>) =
            match content {
                // The article is the bridge's: this page is hidden then, and
                // keeps the quiet words.
                Content::Nothing | Content::Article(_) => (
                    NOTHING,
                    Some(area_icon(area)),
                    gettext("No Article Open"),
                    // With nothing in the list either, the page says no more
                    // than it is empty: the list says what to do.
                    (!list_is_empty)
                        .then(|| gettext("Choose an article from the list to start reading.")),
                    None,
                ),
                Content::Downloading => (
                    OPENING,
                    None,
                    String::new(),
                    None,
                    Some(self.waiting.upcast_ref()),
                ),
                // Not an error (DEC-055): there is nothing to press, only to
                // wait for.
                Content::NotDownloaded => (
                    NOT_DOWNLOADED,
                    Some("folder-download-symbolic"),
                    gettext("Not Downloaded Yet"),
                    Some(gettext(
                        "Lectern downloads an archived article when you open it. Open this one again when you are back online.",
                    )),
                    None,
                ),
                Content::Unavailable => (
                    UNAVAILABLE,
                    Some("text-x-generic-symbolic"),
                    gettext("No Text to Show"),
                    Some(gettext(
                        "Instapaper could not get the text of this article. You can read it on its own page.",
                    )),
                    Some(self.open_in_browser.upcast_ref()),
                ),
                Content::Damaged => (
                    DAMAGED,
                    Some("dialog-warning-symbolic"),
                    gettext("The Text Is Damaged"),
                    Some(gettext(
                        "Lectern cannot read the text it kept for this article. Download it again to get a fresh copy.",
                    )),
                    Some(self.download_again.upcast_ref()),
                ),
                Content::Failed(sentence) => (
                    FAILED,
                    Some("dialog-warning-symbolic"),
                    gettext("Could Not Open the Article"),
                    Some(sentence.clone()),
                    Some(self.try_again.upcast_ref()),
                ),
            };
        page.set_widget_name(name);
        page.set_icon_name(icon);
        page.set_title(&title);
        page.set_description(description.as_deref());
        page.set_child(child);
    }
}

/// A spinner above a line of words: the article is coming.
fn opening() -> gtk::Box {
    let spinner = adw::Spinner::builder()
        .width_request(48)
        .height_request(48)
        .halign(gtk::Align::Center)
        .build();
    let words = gtk::Label::builder()
        .label(gettext("Downloading the article…"))
        .css_classes(["dimmed"])
        .build();
    let page = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(18)
        .halign(gtk::Align::Center)
        .build();
    page.append(&spinner);
    page.append(&words);
    page
}

fn button(label: &str) -> gtk::Button {
    gtk::Button::builder()
        .label(label)
        .halign(gtk::Align::Center)
        .css_classes(["pill", "suggested-action"])
        .build()
}

/// The button of the action that opens the article on its own page: the same
/// action as the item's menu, so that it is done in one place (TAR-069).
fn open_in_browser() -> gtk::Button {
    let open = button(&Id::OpenInBrowser.name(false));
    open.set_action_name(Some(&Id::OpenInBrowser.detailed_name()));
    open
}

/// The icon of an area, for the quiet page.
fn area_icon(area: Area) -> &'static str {
    match area {
        Area::Discover => "compass-symbolic",
        Area::ToRead => "user-bookmarks-symbolic",
        Area::Documents => "text-x-generic-symbolic",
        Area::Books => "book-symbolic",
    }
}
