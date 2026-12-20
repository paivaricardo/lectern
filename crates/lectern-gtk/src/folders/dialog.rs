// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The dialog of New Folder… and Rename Folder…: an `AdwAlertDialog` with a
//! field, Cancel, and Create or Rename (suggested, insensitive while there is
//! no name to ask for).
//!
//! A name that is taken, or that the core refuses, is said in the dialog, which
//! stays with the text so that the person fixes it. `AdwAlertDialog` closes
//! after any response, unless `can-close` is off: it is always off here, and
//! the screen closes the dialog itself ([`NameDialog::close`]).

use relm4::{adw, gtk};

use adw::prelude::*;

use super::words;

/// The response of Cancel, and of Esc.
pub const CANCEL: &str = "cancel";
/// The response of Create and of Rename.
pub const GO: &str = "go";

/// The dialog, its field and the line that tells why a name was refused.
#[derive(Clone)]
pub struct NameDialog {
    alert: adw::AlertDialog,
    entry: gtk::Entry,
    problem: gtk::Label,
}

impl NameDialog {
    /// Makes `alert` into the dialog. Its signals are the caller's:
    /// `connect_response`, `connect_changed` of [`entry`](Self::entry) and
    /// `connect_closed`.
    pub fn new(alert: &adw::AlertDialog) -> Self {
        alert.add_responses(&[(CANCEL, &words::cancel()), (GO, &words::create())]);
        alert.set_response_appearance(GO, adw::ResponseAppearance::Suggested);
        alert.set_default_response(Some(GO));
        alert.set_close_response(CANCEL);
        alert.set_can_close(false);
        alert.set_response_enabled(GO, false);

        let entry = gtk::Entry::new();
        entry.set_activates_default(true);
        entry.set_hexpand(true);
        entry.update_property(&[gtk::accessible::Property::Label(&words::name_field())]);

        let problem = gtk::Label::builder()
            .accessible_role(gtk::AccessibleRole::Alert)
            .xalign(0.0)
            .wrap(true)
            .visible(false)
            .css_classes(["folders-problem", "error"])
            .build();

        let held = gtk::Box::new(gtk::Orientation::Vertical, 6);
        held.append(&entry);
        held.append(&problem);
        alert.set_extra_child(Some(&held));

        Self {
            alert: alert.clone(),
            entry,
            problem,
        }
    }

    #[cfg(test)]
    pub fn alert(&self) -> &adw::AlertDialog {
        &self.alert
    }

    pub fn entry(&self) -> &gtk::Entry {
        &self.entry
    }

    /// Gets it ready to be presented: `renaming` is the name that the folder
    /// has now, or none for a new folder. It gets its words, an empty field or
    /// that name (selected, so that typing replaces it), and no sentence of an
    /// earlier refusal.
    pub fn prepare(&self, renaming: Option<&str>) {
        match renaming {
            None => {
                self.alert.set_heading(Some(&words::new_folder_title()));
                self.alert.set_response_label(GO, &words::create());
                self.entry.set_text("");
            }
            Some(name) => {
                self.alert.set_heading(Some(&words::rename_folder_title()));
                self.alert.set_response_label(GO, &words::rename());
                self.entry.set_text(name);
            }
        }
        self.alert.set_response_enabled(GO, false);
        self.show_problem(None);
        self.entry.select_region(0, -1);
        self.alert.set_focus(Some(&self.entry));
    }

    /// What is typed.
    pub fn typed(&self) -> String {
        self.entry.text().to_string()
    }

    /// Whether Create or Rename can be pressed.
    pub fn set_ready(&self, ready: bool) {
        self.alert.set_response_enabled(GO, ready);
    }

    /// The sentence of a refusal under the field, or none. The field is
    /// marked, and a screen reader says the sentence.
    pub fn show_problem(&self, sentence: Option<&str>) {
        self.problem.set_label(sentence.unwrap_or_default());
        self.problem.set_visible(sentence.is_some());
        if sentence.is_some() {
            self.entry.add_css_class("error");
        } else {
            self.entry.remove_css_class("error");
        }
    }

    /// The focus goes to the field, with the cursor at the end of the text.
    pub fn focus_entry(&self) {
        self.alert.set_focus(Some(&self.entry));
        self.entry.grab_focus();
        self.entry.set_position(-1);
    }

    /// Closes it for good, whatever `can-close` says.
    pub fn close(&self) {
        self.alert.force_close();
    }
}
