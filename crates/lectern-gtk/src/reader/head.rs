// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The head of an article, which scrolls with the text: the site, the title,
//! what the page says of itself, and under them the author, the date, the time it takes to read and the tags
//! (`design/mockups/reader.html`, `.reader-source` to `.reader-byline`).
//!
//! What an article does not have leaves no gap and no separator behind: each
//! piece of the byline is there or is not, and the line wraps instead of
//! cutting. The title, the site and the tags come from outside, so none is ever
//! read as markup.

use gettextrs::gettext;
use jiff::Timestamp;
use lectern_core::facade::row::Row;
use lectern_core::library::types::{Content, TextDirection};
use relm4::gtk::glib;
use relm4::{adw, gtk};

use gtk::prelude::*;

use super::line;
use crate::actions::catalog::Id;
use crate::core::words::title_of;

/// How many colors the tile of a site may have.
const TILES: usize = 8;

/// The head of the article of `row`, whose text is `text`.
pub fn build(row: &Row, text: &Content) -> gtk::Box {
    let head = gtk::Box::new(gtk::Orientation::Vertical, 0);
    head.add_css_class("reader-head");
    if let Some(direction) = text.direction {
        head.set_direction(match direction {
            TextDirection::LeftToRight => gtk::TextDirection::Ltr,
            TextDirection::RightToLeft => gtk::TextDirection::Rtl,
        });
    }
    if let Some(source) = source(row) {
        head.append(&source);
    }
    head.append(&title(row));
    if let Some(dek) = line::description(&row.item) {
        head.append(
            &gtk::Label::builder()
                .label(dek)
                .wrap(true)
                .wrap_mode(gtk::pango::WrapMode::WordChar)
                .xalign(0.0)
                .css_classes(["reader-dek"])
                .build(),
        );
    }
    head.append(&byline(row, text));
    let rule = gtk::Separator::new(gtk::Orientation::Horizontal);
    rule.add_css_class("reader-rule");
    head.append(&rule);
    head
}

/// What follows the text of a page that looked paywalled: a quiet line that
/// says the text may be a part, with the way to the whole one. The design
/// says nothing of it for To Read (`discover.md` leaves it there), so it is
/// the plain way: a dimmed line at the end of the text.
pub fn paywalled(row: &Row) -> gtk::Box {
    let tail = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    tail.add_css_class("reader-tail");
    let label = gtk::Label::builder()
        .label(gettext(
            "The site may have shown only part of this article.",
        ))
        .wrap(true)
        .xalign(0.0)
        .hexpand(true)
        .css_classes(["caption", "dimmed"])
        .build();
    tail.append(&label);
    if row.item.url.is_some() {
        let open = gtk::Button::builder()
            .label(Id::OpenInBrowser.name(false))
            .css_classes(["flat", "caption"])
            .valign(gtk::Align::Center)
            .action_name(Id::OpenInBrowser.detailed_name())
            .build();
        tail.append(&open);
    }
    tail
}

/// The site, with its tile: a link to the original when there is an address.
fn source(row: &Row) -> Option<gtk::Widget> {
    let site = line::site(&row.item)?;
    let tile = gtk::Label::builder()
        .label(initial_of(site))
        .valign(gtk::Align::Center)
        .css_classes(["reader-tile", &format!("reader-tile-{}", tile_color(site))])
        .build();
    tile.set_accessible_role(gtk::AccessibleRole::Presentation);
    let name = gtk::Label::builder()
        .label(site)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .css_classes(["reader-site"])
        .build();
    let inside = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    inside.append(&tile);
    inside.append(&name);
    if row.item.url.is_none() {
        // A document has no page to go to: the site is a name and no more.
        inside.set_halign(gtk::Align::Start);
        inside.add_css_class("reader-source");
        return Some(inside.upcast());
    }
    let link = gtk::Button::builder()
        .child(&inside)
        .halign(gtk::Align::Start)
        .css_classes(["flat", "reader-source"])
        .action_name(Id::OpenInBrowser.detailed_name())
        .build();
    Id::OpenInBrowser.set_tooltip(&link, false);
    Some(link.upcast())
}

fn title(row: &Row) -> gtk::Label {
    let label = gtk::Label::builder()
        .label(title_of(&row.item))
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .xalign(0.0)
        .css_classes(["reader-title"])
        .accessible_role(gtk::AccessibleRole::Heading)
        .build();
    label.update_property(&[gtk::accessible::Property::Level(1)]);
    label
}

/// The author, the date, the time to read and the tags, on a line that wraps.
fn byline(row: &Row, text: &Content) -> adw::WrapBox {
    let byline = adw::WrapBox::builder()
        .child_spacing(12)
        .line_spacing(6)
        .css_classes(["reader-byline"])
        .build();
    if let Some(author) = line::author(&row.item) {
        byline.append(
            &gtk::Label::builder()
                .label(author)
                .xalign(0.0)
                .css_classes(["caption-heading", "reader-author"])
                .build(),
        );
    }
    byline.append(&dim(&date_of(row), "reader-date"));
    if let Some(minutes) = line::whole(text.words) {
        byline.append(&dim(&minutes, "reader-time"));
    }
    // The tags are one thing, closer to each other than to the rest.
    let chips = adw::WrapBox::builder()
        .child_spacing(4)
        .line_spacing(4)
        .build();
    for tag in &row.tags {
        chips.append(
            &gtk::Label::builder()
                .label(&tag.name)
                .css_classes(["tag-chip", "reader-chip"])
                .build(),
        );
    }
    if !row.tags.is_empty() {
        byline.append(&chips);
    }
    byline
}

fn dim(text: &str, class: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(text)
        .xalign(0.0)
        .css_classes(["caption", "numeric", "dimmed", class])
        .build()
}

/// "Today", "Yesterday", "Nov 25": when the article was published, or when it
/// was saved if the page did not say, told as the row of the list tells it.
fn date_of(row: &Row) -> String {
    let moment = row.item.published_at.unwrap_or(row.item.saved_at);
    crate::list::day::label(
        moment.as_second(),
        Timestamp::now().as_second(),
        &glib::TimeZone::local(),
        &crate::list::day::Formats::translated(),
    )
}

/// The date the page shows with the head of the article.
pub fn date_label(row: &Row) -> String {
    date_of(row)
}

/// The letter on the tile of a site.
pub fn initial_of(site: &str) -> String {
    site.chars()
        .find(|letter| letter.is_alphanumeric())
        .map_or_else(String::new, |letter| letter.to_uppercase().collect())
}

/// A color for a site, always the same one.
pub fn tile_color(site: &str) -> usize {
    site.bytes().fold(0_usize, |sum, byte| {
        sum.wrapping_mul(31).wrapping_add(usize::from(byte))
    }) % TILES
}
