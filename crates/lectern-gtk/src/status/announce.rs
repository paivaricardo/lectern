// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What a screen reader is told by this folder, in one place, so that a test
//! can read what was said: GTK does not give an announcement back.
//!
//! Two things are said, and nothing else: the token that stopped working, and
//! the banner of "no connection" when it comes (`mod.rs` and `offline.rs`).

use relm4::gtk;

use gtk::prelude::*;

#[cfg(test)]
thread_local! {
    static SAID: std::cell::RefCell<Vec<(String, gtk::AccessibleAnnouncementPriority)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// Tells the screen reader `text`, as `widget`.
pub fn say(
    widget: &impl IsA<gtk::Widget>,
    text: &str,
    priority: gtk::AccessibleAnnouncementPriority,
) {
    #[cfg(test)]
    SAID.with(|said| said.borrow_mut().push((text.to_owned(), priority)));
    // Not on the headless display: what GTK 4.24 uses there in place of a screen
    // reader has no way to announce, and the process dies (a null function) once
    // the widget is one that it knows.
    #[cfg(not(test))]
    widget.upcast_ref::<gtk::Widget>().announce(text, priority);
    #[cfg(test)]
    let _ = widget;
}

/// Everything that was said so far in this test, in order.
#[cfg(test)]
pub fn said() -> Vec<(String, gtk::AccessibleAnnouncementPriority)> {
    SAID.with(|said| said.borrow().clone())
}
