// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The keyboard, with real key events: a key typed on the display goes through
//! GTK as it would from a keyboard, to the widget in focus first.
//!
//! A call of `activate()` on an action proves that the action is wired. It
//! proves nothing about a key: which widget answers it first (an entry takes
//! the letters, the application takes `Ctrl+N`) is GTK's order, and only a key
//! that goes through it shows what the person gets.

use std::cell::RefCell;
use std::rc::Rc;

use gtk::gdk::{Key, ModifierType};
use lectern_core::facade::state::{Account, Status, Token};
use relm4::{adw, gtk};

use super::tests::{open, open_on, window_of};
use super::*;
use crate::actions::catalog;
use crate::contract::ItemId;
use crate::testing::display::{press, resize, type_char, wait_for_frames, wait_until};
use crate::testing::fixture::Fixture;
use crate::testing::widget_inspection::find_descendant_by_type;
use crate::testing::ComponentTester;

/// The actions that fired, in order.
type Fired = Rc<RefCell<Vec<Id>>>;

const NONE: ModifierType = ModifierType::empty();
const CTRL: ModifierType = ModifierType::CONTROL_MASK;

/// A shell at the medium width, with an article open, the search open and the
/// focus in its entry, and a log of every action that fires.
struct Typing {
    shell: ComponentTester<Window>,
    window: adw::ApplicationWindow,
    fired: Fired,
    entry: gtk::SearchEntry,
}

impl Typing {
    fn new() -> Self {
        // With an account: without one Sync Now is off, and so is its key.
        let fixture = Fixture::new();
        let (core, script) = fixture.scripted();
        *script.status.lock().expect("a lock") = Some(Status {
            account: Account::Connected {
                username: None,
                sync: true,
                last_sync: None,
                token: Token::Working,
            },
            ..Status::nothing()
        });
        let shell = open_on(core, fixture);
        let window = window_of(&shell);
        resize(&window, 1024, 768);

        let fired = Fired::default();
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
        // The core says that something can be undone: that is what turns Undo on.
        shell.send_input(Msg::Core(Event::Undo(Some(UndoKind::Like(true)))));
        shell.send_input(Msg::Action(Id::Search));
        shell.process_events();
        wait_for_frames(&window, 1);

        let entry: gtk::SearchEntry =
            find_descendant_by_type(shell.model().list.widget()).expect("the search entry");
        entry.grab_focus();
        wait_until("the focus", || {
            entry.has_focus() || focus_is_in_entry(&window, &entry)
        });
        Self {
            shell,
            window,
            fired,
            entry,
        }
    }

    fn fired(&self) -> Vec<Id> {
        self.fired.borrow().clone()
    }

    /// Takes the focus out of the entry, to somewhere that no widget takes
    /// the letters.
    fn focus_nothing(&self) {
        // On the button of Main Menu: the window gives the focus back to where
        // it was when it is left on nothing, and that was the entry.
        let menu =
            crate::testing::widget_inspection::find_all_descendants_by_type::<gtk::MenuButton>(
                self.shell.model().list.widget(),
            )
            .into_iter()
            .find(|button| button.icon_name().as_deref() == Some("open-menu-symbolic"))
            .expect("the button of Main Menu");
        menu.child_focus(gtk::DirectionType::TabForward);
        self.shell.process_events();
        assert!(
            GtkWindowExt::focus(&self.window).is_some_and(|focus| focus.is_ancestor(&menu)),
            "the focus is on Main Menu's button"
        );
    }
}

fn focus_is_in_entry(window: &adw::ApplicationWindow, entry: &gtk::SearchEntry) -> bool {
    GtkWindowExt::focus(window).is_some_and(|focus| focus.is_ancestor(entry))
}

#[gtk::test]
fn the_letters_typed_in_the_search_are_text_and_act_on_the_article_of_no_one() {
    let typing = Typing::new();

    // Every key of the list and of the article that is a letter: the person
    // is writing "altjkA", and the article stays where it is.
    for letter in ['a', 'l', 't', 'j', 'k', 'A'] {
        type_char(letter);
    }

    assert_eq!(typing.entry.text(), "altjkA");
    assert_eq!(typing.fired(), []);
}

#[gtk::test]
fn delete_and_undo_in_the_search_edit_its_text_and_do_not_touch_the_article() {
    let typing = Typing::new();
    typing.entry.set_text("abc");
    typing.entry.set_position(0);

    // Delete takes the "a" and not the article.
    press(Key::Delete, NONE);
    assert_eq!(typing.entry.text(), "bc");
    // Ctrl+Z is the entry's own undo.
    press(Key::z, CTRL);
    assert_eq!(typing.entry.text(), "abc");

    assert_eq!(typing.fired(), []);
}

#[gtk::test]
fn the_letters_act_outside_the_search() {
    let typing = Typing::new();
    typing.focus_nothing();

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

    assert_eq!(
        typing.fired(),
        [
            Id::NextItem,
            Id::PreviousItem,
            Id::Archive,
            Id::Favorite,
            Id::EditTags,
            Id::Delete,
            Id::Undo,
        ]
    );
}

#[gtk::test]
fn a_letter_with_nothing_open_does_nothing() {
    let typing = Typing::new();
    typing
        .shell
        .send_input(Msg::List(list::Output::Selected(None)));
    typing.shell.process_events();
    typing.focus_nothing();

    // The item keys are off with no item; the keys of the list still work.
    for key in [Key::a, Key::l, Key::t, Key::Delete] {
        press(key, NONE);
    }
    assert_eq!(typing.fired(), []);
    press(Key::j, NONE);
    assert_eq!(typing.fired(), [Id::NextItem]);
}

#[gtk::test]
fn the_keys_with_a_modifier_still_act_in_the_search() {
    let typing = Typing::new();

    press(Key::_1, CTRL);
    press(Key::r, CTRL);
    press(Key::F9, NONE);

    assert_eq!(
        typing.fired(),
        [Id::AreaDiscover, Id::SyncNow, Id::ToggleSidebar]
    );
    assert_eq!(typing.entry.text(), "", "no letter reached the entry");
}

#[gtk::test]
fn ctrl_n_acts_in_the_search_too() {
    // By itself: the popover that it opens takes the keys that follow, and the
    // key is To Read's only, so it cannot come after Ctrl+1.
    let typing = Typing::new();

    press(Key::n, CTRL);

    assert_eq!(typing.fired(), [Id::SaveArticle]);
    assert_eq!(typing.entry.text(), "", "no letter reached the entry");
}

#[gtk::test]
fn the_typed_keys_wait_for_the_widget_in_focus_and_the_others_do_not() {
    // What a popover with an entry needs, since its keys go the same way as
    // the search's: the window takes a letter only in the bubble phase, after
    // the widget in focus, and an accelerator of the application is offered
    // to the window before it. (The keys do reach a popover on Broadway, with
    // `press`: `save::tests` types Return, the keypad's Enter and Esc into
    // Save's. This test proves the order itself, in the controllers.)
    let shell = open();
    let window = window_of(&shell);

    let controllers: Vec<gtk::ShortcutController> = window
        .observe_controllers()
        .iter::<gtk::glib::Object>()
        .flatten()
        .filter_map(|controller| controller.downcast().ok())
        .collect();
    let typed: Vec<_> = controllers
        .iter()
        .filter(|controller| controller.name().as_deref() == Some(catalog::TYPED_KEYS))
        .collect();
    assert_eq!(typed.len(), 1, "one controller for the typed keys");
    assert_eq!(typed[0].propagation_phase(), gtk::PropagationPhase::Bubble);
    let shortcuts = typed[0].n_items();
    let expected: usize = catalog::ALL
        .iter()
        .flat_map(|def| def.id.accels())
        .filter(|accel| catalog::delivery_of(accel) == catalog::Delivery::Typed)
        .count();
    // And Reading Settings (R), which the popover of the reader installs on the
    // window and the catalog does not list.
    assert_eq!(shortcuts as usize, expected + 1);
    assert!(expected >= 7, "j, k, a, l, t, Delete and Ctrl+Z");

    // And none of them is the application's.
    let app = main_application();
    for def in catalog::ALL {
        for accel in def.id.accels() {
            let is_app = app
                .accels_for_action(&def.id.detailed_name())
                .contains(&(*accel).into());
            assert_eq!(
                is_app,
                catalog::delivery_of(accel) == catalog::Delivery::Accelerator,
                "{accel}"
            );
        }
    }
}

#[gtk::test]
fn the_search_opens_again_with_ctrl_f_after_escape() {
    let typing = Typing::new();
    let bar: gtk::SearchBar =
        find_descendant_by_type(typing.shell.model().list.widget()).expect("the search bar");
    assert!(bar.is_search_mode());

    for round in 1..=2 {
        press(Key::Escape, NONE);
        assert!(
            !bar.is_search_mode(),
            "round {round}: Esc closes the search"
        );
        press(Key::f, CTRL);
        assert!(bar.is_search_mode(), "round {round}: Ctrl+F opens it again");
        wait_until("the focus in the entry", || {
            focus_is_in_entry(&typing.window, &typing.entry)
        });
    }
    assert_eq!(typing.fired(), [Id::Search, Id::Search]);
}
