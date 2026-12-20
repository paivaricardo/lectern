// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The loose letter keys belong to the list and the article (`shell.md`,
//! "Keys"): with a dialog over the window, none of them reaches the article
//! behind it. Nobody sees what Delete does there.

use std::cell::RefCell;
use std::rc::Rc;

use gtk::gdk::{Key, ModifierType};
use relm4::{adw, gtk};

use super::tests::{open, window_of};
use super::*;
use crate::actions::catalog;
use crate::contract::ItemId;
use crate::testing::display::{press, resize, wait_for_frames, wait_until};
use crate::testing::ComponentTester;

const NONE: ModifierType = ModifierType::empty();
const CTRL: ModifierType = ModifierType::CONTROL_MASK;

/// An article open in To Read, and a log of every action that fires.
fn with_an_article_open() -> (
    ComponentTester<Window>,
    adw::ApplicationWindow,
    Rc<RefCell<Vec<Id>>>,
) {
    let shell = open();
    let window = window_of(&shell);
    resize(&window, 1400, 900);
    let fired = Rc::new(RefCell::new(Vec::new()));
    for def in catalog::ALL {
        if let Some(action) = window
            .lookup_action(def.name)
            .and_downcast::<gtk::gio::SimpleAction>()
        {
            let log = Rc::clone(&fired);
            let id = def.id;
            action.connect_activate(move |_, _| log.borrow_mut().push(id));
        }
    }
    shell.send_input(Msg::List(list::Output::Selected(Some(OpenItem {
        id: ItemId(7),
        archived: false,
        liked: false,
    }))));
    shell.send_input(Msg::Reader(reader::Output::Actions(
        actions::Output::Enabled(Id::Undo, true),
    )));
    shell.process_events();
    wait_for_frames(&window, 1);
    (shell, window, fired)
}

/// Types every key that the list and the article answer to.
fn type_the_keys_of_the_article() {
    for (key, state) in [
        (Key::j, NONE),
        (Key::k, NONE),
        (Key::a, NONE),
        (Key::l, NONE),
        (Key::t, NONE),
        (Key::Delete, NONE),
        (Key::z, CTRL),
    ] {
        press(key, state);
    }
}

fn keys_in_a_dialog_do_not_reach_the_article(
    open_the_dialog: impl FnOnce(&ComponentTester<Window>),
) {
    let (shell, window, fired) = with_an_article_open();
    open_the_dialog(&shell);
    wait_until("the dialog", || {
        shell.process_events();
        window
            .visible_dialog()
            .is_some_and(|dialog| dialog.is_mapped())
    });
    wait_for_frames(&window, 2);
    // Where the dialog put the focus, and then on whatever Tab leads to.
    let focus = GtkWindowExt::focus(&window).expect("the focus is somewhere");
    assert!(
        window
            .visible_dialog()
            .is_some_and(|dialog| focus.is_ancestor(&dialog)),
        "the focus is in the dialog, not in {focus:?}"
    );
    type_the_keys_of_the_article();
    assert_eq!(*fired.borrow(), [], "where the dialog put the focus");

    press(Key::Tab, NONE);
    wait_for_frames(&window, 1);
    type_the_keys_of_the_article();
    assert_eq!(*fired.borrow(), [], "after Tab");
}

#[gtk::test]
fn the_letters_typed_in_preferences_do_not_reach_the_article() {
    keys_in_a_dialog_do_not_reach_the_article(|shell| {
        shell.send_input(Msg::Action(Id::Preferences));
    });
}

#[gtk::test]
fn the_letters_typed_in_the_shortcuts_window_do_not_reach_the_article() {
    keys_in_a_dialog_do_not_reach_the_article(|shell| {
        shell.send_input(Msg::Action(Id::KeyboardShortcuts));
    });
}

#[gtk::test]
fn the_letters_typed_in_about_do_not_reach_the_article() {
    keys_in_a_dialog_do_not_reach_the_article(|shell| {
        shell.send_input(Msg::Action(Id::About));
    });
}
