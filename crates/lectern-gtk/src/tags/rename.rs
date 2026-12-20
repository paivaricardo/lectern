// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The dialog of Rename Tag…: an `AdwAlertDialog` with a heading, an entry that
//! holds the name the tag has, selected, and Cancel and Rename. Rename is the
//! suggested, default response, and is off while the name is blank or
//! unchanged.
//!
//! A rename of a tag that is on thousands of articles can take seconds, so the
//! dialog shows that it works (a spinner under the entry, Rename off) and may
//! be closed without stopping the work. A refusal is told inside the dialog,
//! which stays open with the text, so that the name can be mended.
//!
//! libadwaita closes an alert on any response, and tells the response only
//! then, unless `can-close` is off: with it off a response arrives at once and
//! the dialog stays, and Esc arrives as `close-attempt`. So it is always off
//! here, and this screen closes the dialog itself (`force_close`) on Cancel,
//! on Esc and when the rename worked. What an alert does not give: a spinner
//! in the Rename button itself (its buttons hold text only), so the spinner is
//! under the entry.

use std::cell::Cell;
use std::rc::Rc;

use gettextrs::gettext;
use relm4::adw::prelude::*;
use relm4::gtk::glib;
use relm4::{adw, gtk, ComponentSender};

use super::suggest::{self, Renaming};
use super::{EditTags, Input};

const CANCEL: &str = "cancel";
const RENAME: &str = "rename";

/// The dialog, as the screen holds it while it is on screen.
pub struct Dialog {
    widget: adw::AlertDialog,
    entry: gtk::Entry,
    problem: gtk::Label,
    spinner: gtk::Box,
    /// The name the tag has now.
    current: String,
}

impl Dialog {
    /// A dialog for the tag called `current`. What the person does comes back
    /// as `Input::Rename` (the name, as typed) and `Input::RenameClosed`.
    pub fn new(current: &str, sender: &ComponentSender<EditTags>) -> Self {
        let entry = gtk::Entry::new();
        entry.set_text(current);
        entry.set_activates_default(true);
        entry.update_property(&[gtk::accessible::Property::Label(&gettext("Name"))]);
        let problem = gtk::Label::new(None);
        problem.add_css_class("error");
        problem.set_wrap(true);
        problem.set_xalign(0.0);
        problem.set_visible(false);
        let spinner = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        spinner.set_halign(gtk::Align::Center);
        let turning = adw::Spinner::new();
        turning.set_size_request(16, 16);
        spinner.append(&turning);
        spinner.set_visible(false);

        let column = gtk::Box::new(gtk::Orientation::Vertical, 12);
        column.append(&entry);
        column.append(&problem);
        column.append(&spinner);

        let dialog = adw::AlertDialog::new(Some(&gettext("Rename Tag")), None);
        dialog.add_responses(&[(CANCEL, &gettext("Cancel")), (RENAME, &gettext("Rename"))]);
        dialog.set_response_appearance(RENAME, adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some(RENAME));
        dialog.set_close_response(CANCEL);
        dialog.set_response_enabled(RENAME, false);
        dialog.set_extra_child(Some(&column));
        dialog.set_can_close(false);

        let current = current.to_owned();
        entry.connect_changed({
            let (dialog, problem, current) = (dialog.clone(), problem.clone(), current.clone());
            move |entry| {
                // What was said of the old text is not said of the new.
                problem.set_visible(false);
                dialog.set_response_enabled(RENAME, ready(&current, &entry.text()));
            }
        });
        let input = sender.input_sender().clone();
        // A click on a button is a close attempt and then the response; Esc is
        // the attempt alone. So an attempt is Esc when no response follows it.
        let answered = Rc::new(Cell::new(false));
        dialog.connect_response(None, {
            let (entry, input, answered) = (entry.clone(), input.clone(), answered.clone());
            move |dialog, response| {
                answered.set(true);
                if response == RENAME {
                    let _ = input.send(Input::Rename(entry.text().to_string()));
                } else {
                    dialog.force_close();
                }
            }
        });
        dialog.connect_close_attempt(move |dialog| {
            answered.set(false);
            let dialog = dialog.clone();
            let answered = answered.clone();
            glib::idle_add_local_once(move || {
                if !answered.get() {
                    dialog.force_close();
                }
            });
        });
        dialog.connect_closed(move |_| {
            let _ = input.send(Input::RenameClosed);
        });

        Self {
            widget: dialog,
            entry,
            problem,
            spinner,
            current,
        }
    }

    /// Shows the dialog over `parent`, the name selected.
    pub fn present(&self, parent: &impl IsA<gtk::Widget>) {
        self.widget.present(Some(parent));
        self.entry.grab_focus();
        self.entry.select_region(0, -1);
    }

    /// The rename is under way: the spinner turns and Rename is off, and the
    /// name stays as it was asked. Cancel still closes the dialog.
    pub fn working(&self) {
        self.problem.set_visible(false);
        self.widget.set_response_enabled(RENAME, false);
        self.entry.set_sensitive(false);
        self.spinner.set_visible(true);
    }

    /// Instapaper or the library refused: `sentence` says so inside the
    /// dialog, which stays open with the text, for the name to be mended.
    pub fn refused(&self, sentence: &str) {
        self.spinner.set_visible(false);
        self.entry.set_sensitive(true);
        self.widget
            .set_response_enabled(RENAME, ready(&self.current, &self.entry.text()));
        self.problem.set_text(sentence);
        self.problem.set_visible(true);
        self.entry.grab_focus();
    }

    /// The rename worked: the dialog goes.
    pub fn close(&self) {
        self.widget.force_close();
    }

    /// The dialog itself, for the tests.
    #[cfg(test)]
    pub fn dialog(&self) -> &adw::AlertDialog {
        &self.widget
    }

    /// The entry of the name, for the tests.
    #[cfg(test)]
    pub fn entry(&self) -> &gtk::Entry {
        &self.entry
    }

    /// The line that tells a refusal, for the tests.
    #[cfg(test)]
    pub fn problem(&self) -> &gtk::Label {
        &self.problem
    }

    /// The spinner, for the tests.
    #[cfg(test)]
    pub fn spinner(&self) -> &gtk::Box {
        &self.spinner
    }
}

/// Whether `typed` is a new name for the tag now called `current`.
fn ready(current: &str, typed: &str) -> bool {
    matches!(suggest::renaming(current, typed), Renaming::Ready(_))
}
