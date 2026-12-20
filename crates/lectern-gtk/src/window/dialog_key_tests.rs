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

/// The shortcuts of the typed keys, as the window has them: what each does
/// when its key reaches the window and the controller of the bubble phase
/// offers it.
fn the_typed_shortcuts_of(window: &adw::ApplicationWindow) -> Vec<gtk::Shortcut> {
    let controller = window
        .observe_controllers()
        .iter::<gtk::glib::Object>()
        .flatten()
        .filter_map(|controller| controller.downcast::<gtk::ShortcutController>().ok())
        .find(|controller| controller.name().as_deref() == Some(catalog::TYPED_KEYS))
        .expect("the controller of the typed keys");
    let shortcuts: Vec<gtk::Shortcut> = (0..controller.n_items())
        .filter_map(|at| controller.item(at).and_downcast::<gtk::Shortcut>())
        .collect();
    assert!(shortcuts.len() >= 7, "j, k, a, l, t, Delete and Ctrl+Z");
    shortcuts
}

/// Offers every typed key to the window, with a dialog over it and the focus
/// nowhere, and the actions of the window alive: not one of them reaches the
/// article.
///
/// What the guard decides is the answer of the controller of the typed keys to
/// a key that it is offered in that state, and that is what is asked here, key
/// by key, with no display between. (The key that a person types does not get
/// there by itself in a test: with a widget of the dialog in focus the key
/// stops in the dialog, and the dialog gives the focus back to itself at
/// once; the test of the keys below makes the window meet them with the focus
/// nowhere.)
fn typed_keys_offered_with_the_focus_nowhere_do_not_reach_the_article(
    open_what_covers_the_window: impl FnOnce(&ComponentTester<Window>),
) {
    let (shell, window, fired) = with_an_article_open();
    let shortcuts = the_typed_shortcuts_of(&window);
    // Before the dialog: the focus nowhere is a state in which the keys do act
    // on the article, or the proof below sees nothing.
    GtkWindowExt::set_focus(&window, None::<&gtk::Widget>);
    for shortcut in &shortcuts {
        let action = shortcut.action().expect("an action");
        action.activate(gtk::ShortcutActionFlags::empty(), &window, None);
    }
    shell.process_events();
    assert!(
        !fired.borrow().is_empty(),
        "with no dialog the typed keys act on the article: {:?}",
        fired.borrow()
    );
    fired.borrow_mut().clear();

    open_what_covers_the_window(&shell);
    wait_until("the dialog", || {
        shell.process_events();
        window
            .visible_dialog()
            .is_some_and(|dialog| dialog.is_mapped())
    });
    wait_for_frames(&window, 2);
    // The actions are enabled as they were before the dialog came (the window
    // takes them away a moment after it): the guard of the key is what keeps
    // the key from them, whatever the actions say.
    for def in catalog::ALL {
        if let Some(action) = window
            .lookup_action(def.name)
            .and_downcast::<gtk::gio::SimpleAction>()
        {
            action.set_enabled(true);
        }
    }
    for shortcut in &shortcuts {
        GtkWindowExt::set_focus(&window, None::<&gtk::Widget>);
        assert!(
            GtkWindowExt::focus(&window).is_none(),
            "the focus is nowhere"
        );
        let action = shortcut.action().expect("an action");
        let taken = action.activate(gtk::ShortcutActionFlags::empty(), &window, None);
        assert!(!taken, "the key is left to the dialog");
    }
    shell.process_events();
    assert_eq!(*fired.borrow(), [], "with nothing in focus");
}

#[gtk::test]
fn a_letter_offered_with_nothing_in_focus_and_preferences_open_does_not_reach_the_article() {
    typed_keys_offered_with_the_focus_nowhere_do_not_reach_the_article(|shell| {
        shell.send_input(Msg::Action(Id::Preferences));
    });
}

#[gtk::test]
fn a_letter_offered_with_nothing_in_focus_and_about_open_does_not_reach_the_article() {
    typed_keys_offered_with_the_focus_nowhere_do_not_reach_the_article(|shell| {
        shell.send_input(Msg::Action(Id::About));
    });
}

/// Every key that the list and the article take as typed, as the catalog says.
fn the_typed_keys_of_the_catalog() -> Vec<(Key, ModifierType)> {
    let mut keys = Vec::new();
    for def in catalog::ALL {
        for accel in def.id.accels() {
            if catalog::delivery_of(accel) != catalog::Delivery::Typed {
                continue;
            }
            let (key, state) = gtk::accelerator_parse(*accel).expect("an accelerator");
            keys.push((key, state));
        }
    }
    keys
}

/// Each typed key of the catalog is written to the display with a dialog over
/// the window, and the dialog takes it in its widget in focus: a key that goes
/// to a widget in a dialog stops there and never meets the controller of the
/// window (this test used to pass without the guard for that reason). The
/// focus that a person's keyboard has when the key reaches the window and
/// nothing has it is made here: a controller on the dialog, in the capture
/// phase, takes the focus away and hands the key to the window, as the display
/// does for a key that comes when the focus is nowhere.
#[gtk::test]
fn a_key_that_reaches_the_window_with_nothing_in_focus_and_preferences_open_does_not_reach_the_article(
) {
    let (shell, window, fired) = with_an_article_open();
    shell.send_input(Msg::Action(Id::Preferences));
    wait_until("the dialog", || {
        shell.process_events();
        window
            .visible_dialog()
            .is_some_and(|dialog| dialog.is_mapped())
    });
    wait_for_frames(&window, 2);
    // The actions are enabled as they were before the dialog came: the guard
    // of the key is what keeps the key from them, whatever the actions say.
    for def in catalog::ALL {
        if let Some(action) = window
            .lookup_action(def.name)
            .and_downcast::<gtk::gio::SimpleAction>()
        {
            action.set_enabled(true);
        }
    }
    let (sent, taken) = (
        Rc::new(std::cell::Cell::new(0)),
        Rc::new(std::cell::Cell::new(0)),
    );
    let controller = gtk::EventControllerKey::new();
    controller.set_propagation_phase(gtk::PropagationPhase::Capture);
    {
        let (window, sent, taken) = (window.clone(), Rc::clone(&sent), Rc::clone(&taken));
        controller.connect_key_pressed(move |controller, _, _, _| {
            GtkWindowExt::set_focus(&window, None::<&gtk::Widget>);
            sent.set(sent.get() + 1);
            if controller.forward(&window) {
                taken.set(taken.get() + 1);
            }
            gtk::glib::Propagation::Stop
        });
    }
    let dialog = window.visible_dialog().expect("the dialog");
    dialog.add_controller(controller.clone());
    let keys = the_typed_keys_of_the_catalog();
    assert!(
        keys.contains(&(Key::j, NONE))
            && keys.contains(&(Key::Delete, NONE))
            && keys.contains(&(Key::z, CTRL)),
        "the letters, Delete and Ctrl+Z: {keys:?}"
    );
    for (key, state) in &keys {
        press(*key, *state);
    }
    shell.process_events();
    dialog.remove_controller(&controller);
    assert_eq!(sent.get(), keys.len(), "every key went to the window");
    assert_eq!(taken.get(), 0, "the window took none of them");
    assert_eq!(*fired.borrow(), [], "with nothing in focus");
}
