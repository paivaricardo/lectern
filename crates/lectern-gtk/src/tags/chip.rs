// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The tag chip, which the app draws in one way wherever a tag shows: on a row
//! of the list, in the reader's header and in the popover of Edit Tags.

use gettextrs::gettext;
use relm4::gtk;
use relm4::gtk::pango;
use relm4::gtk::prelude::*;

/// How many characters of a name a chip shows before it cuts the name with an
/// ellipsis: a long name must not push the row or the popover wider.
const MAX_CHARS: i32 = 28;

/// A tag as a chip: its name in a rounded rectangle with a tint (`.tag-chip`,
/// in `style.css` and refined in `tags.css`).
///
/// The name comes from outside, so it is text and never markup, on one line,
/// and cut at the end when it is long.
// The list and the reader take it from here (TAR-067, TAR-076); the popover
// has its own chip, a button.
pub fn chip(name: &str) -> gtk::Label {
    let chip = name_label(name);
    chip.add_css_class("tag-chip");
    chip
}

/// The name of a tag as a label: plain text, one line, cut at the end.
pub(super) fn name_label(name: &str) -> gtk::Label {
    let label = gtk::Label::new(None);
    label.set_use_markup(false);
    label.set_text(name);
    label.set_single_line_mode(true);
    label.set_ellipsize(pango::EllipsizeMode::End);
    label.set_max_width_chars(MAX_CHARS);
    label
}

/// A chip that is a button, as the popover draws them: `child` inside, and
/// `label` for what a screen reader says (the name is the accessible name of a
/// button with no text of its own).
pub(super) fn button(child: &impl IsA<gtk::Widget>, label: &str) -> gtk::Button {
    let button = gtk::Button::new();
    button.add_css_class("tag-chip");
    button.add_css_class("tags-chip");
    button.set_child(Some(child));
    button.update_property(&[gtk::accessible::Property::Label(label)]);
    button
}

/// The chip of a tag the article has, with the "x" that takes it off.
pub(super) fn removable(name: &str) -> gtk::Button {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    row.append(&name_label(name));
    row.append(&gtk::Image::from_icon_name("window-close-symbolic"));
    let button = button(&row, &gettext("Remove tag {}").replace("{}", name));
    button.set_tooltip_text(Some(&gettext("Remove Tag")));
    button
}

/// The chip of a suggestion: the name alone, or the sentence that creates it.
pub(super) fn suggestion(text: &str) -> gtk::Button {
    button(&name_label(text), text)
}
