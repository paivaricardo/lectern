// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the reader's column lends to the modules that hang from it (TAR-090).
//! TAR-101 owns this file, and [`super::state`], after TAR-090.
//!
//! Each module of the reader (the selection bar, Look Up, the find bar, the
//! reading settings, the progress line, the page-turn buttons, fullscreen and
//! Zen mode) has an `attach` that the column calls once, when it is built, with
//! a [`Column`]. The module adds what it owns to these widgets, connects its
//! own signals and subscribes to the [`State`]; the column and the window are
//! never edited to make room for it. A module that has nothing to add yet has
//! an `attach` with an empty body, which adds no widget and connects nothing:
//! the tree that a screen reader and the Tab key see is the same as before it.
//!
//! The widgets are borrowed: the module clones what it keeps.
//!
//! # The buttons at the end of the header
//!
//! `pack_end` puts each new button to the left of the ones before it. The
//! design wants Find in Article, then Reading Settings, then More Actions, from
//! the left, and More Actions is packed by the column before any hook runs. So
//! [`ORDER`] hangs `reading` before `findbar`, and a test packs a button for
//! each through it.

use std::rc::Rc;

use relm4::adw;
use relm4::gtk;

use super::state::State;
use crate::contract::Services;

/// The widgets of the article page that its modules may add to.
pub struct Column<'a> {
    /// The pane: its top bars (the header, the band, the find bar), its
    /// content and its bottom bar. Fullscreen and Zen reveal and hide the bars
    /// through it.
    pub root: &'a adw::ToolbarView,
    /// The header: the buttons of the end go here (Find in Article, Reading
    /// Settings), and Leave Fullscreen takes the place of the window buttons.
    pub header: &'a adw::HeaderBar,
    /// The bar at the bottom, where the item's buttons go when the window is
    /// narrow (up to 860 sp). Find in Article goes there too: add it after the
    /// item's buttons, which the column puts first when it moves them in.
    pub bottom: &'a gtk::Box,
    /// The body: the page, and over it what points at the text (the selection
    /// bar, Look Up) or sits over its margins (the page-turn buttons, the
    /// progress line in fullscreen, the line of Zen mode).
    pub body: &'a gtk::Overlay,
    /// What a module asks the core with, and the way to the toasts.
    pub services: &'a Services,
    /// What is known of the article that is open, and the way to hear of it.
    pub state: &'a Rc<State>,
}

/// The modules that hang from the column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Hook {
    Selection,
    Lookup,
    Reading,
    FindBar,
    Progress,
    TurnButtons,
    Fullscreen,
    Zen,
}

/// The order in which the hooks run. Reading Settings comes before Find in
/// Article: see "The buttons at the end of the header" above.
pub(super) const ORDER: [Hook; 8] = [
    Hook::Selection,
    Hook::Lookup,
    Hook::Reading,
    Hook::FindBar,
    Hook::Progress,
    Hook::TurnButtons,
    Hook::Fullscreen,
    Hook::Zen,
];

/// Calls the `attach` of a module.
fn attach(hook: Hook, column: &Column) {
    match hook {
        Hook::Selection => crate::selection::attach(column),
        Hook::Lookup => crate::lookup::attach(column),
        Hook::Reading => crate::reading::attach(column),
        Hook::FindBar => crate::findbar::attach(column),
        Hook::Progress => super::progress::attach(column),
        Hook::TurnButtons => super::turn_buttons::attach(column),
        Hook::Fullscreen => crate::fullscreen::attach(column),
        Hook::Zen => crate::zen::attach(column),
    }
}

/// Hangs every module of Stage 4 that the column carries, each by its own hook,
/// in the order of [`ORDER`], once, when the column is built.
pub(super) fn hang(column: &Column) {
    hang_with(column, attach);
}

/// [`hang`] with the call of each hook given, for the test of the order.
fn hang_with(column: &Column, attach: impl Fn(Hook, &Column)) {
    for hook in ORDER {
        attach(hook, column);
    }
}

#[cfg(test)]
mod tests {
    use adw::prelude::*;

    use super::*;
    use crate::testing::display::{start_application, wait_for_frames, wait_until};

    #[gtk::test]
    fn the_buttons_of_the_end_of_the_header_come_in_the_order_of_the_design() {
        let app = start_application();
        let root = adw::ToolbarView::new();
        let header = adw::HeaderBar::new();
        let more = gtk::Button::with_label("More Actions");
        // What the column does before its hooks.
        header.pack_end(&more);
        root.add_top_bar(&header);
        let bottom = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        let body = gtk::Overlay::new();
        let fixture = crate::testing::fixture::Fixture::with_library();
        let (toasts, _notices) = crate::testing::fixture::Notices::collect();
        let services = Services {
            core: fixture.core(),
            toasts,
        };
        let state = State::new();
        let column = Column {
            root: &root,
            header: &header,
            bottom: &bottom,
            body: &body,
            services: &services,
            state: &state,
        };
        // Two stand-ins that pack a button where the real hooks will, called in
        // the real order of the hooks; the others do nothing.
        let find = gtk::Button::with_label("Find in Article");
        let reading = gtk::Button::with_label("Reading Settings");
        hang_with(&column, |hook, column| match hook {
            Hook::FindBar => column.header.pack_end(&find),
            Hook::Reading => column.header.pack_end(&reading),
            _ => {}
        });

        let window = adw::ApplicationWindow::new(&app);
        window.set_default_size(900, 300);
        window.set_content(Some(&root));
        window.present();
        wait_until("the header", || more.width() > 0);
        wait_for_frames(&window, 2);
        let left = |button: &gtk::Button| {
            button
                .compute_point(&header, &gtk::graphene::Point::new(0.0, 0.0))
                .expect("the button is in the header")
                .x()
        };
        assert!(
            left(&find) < left(&reading) && left(&reading) < left(&more),
            "from the left: Find in Article {}, Reading Settings {}, More Actions {}",
            left(&find),
            left(&reading),
            left(&more)
        );
        window.destroy();
    }

    #[test]
    fn reading_hangs_before_the_find_bar_and_every_hook_is_called_once() {
        let at = |wanted: Hook| ORDER.iter().position(|hook| *hook == wanted).expect("in");
        assert!(at(Hook::Reading) < at(Hook::FindBar));
        let mut sorted: Vec<String> = ORDER.iter().map(|hook| format!("{hook:?}")).collect();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), 8);
    }
}
