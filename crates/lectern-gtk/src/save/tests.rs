// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Save an Article, one rule per test: the three forms of the popover, the
//! address, what Save asks of the core, the toasts that follow the core's
//! answer, and, on a real core with the fake Instapaper, that nothing goes to
//! Instapaper when the switch is off or when the person chose "Save Only in
//! Lectern".

use std::sync::Arc;

use lectern_core::facade::answer::Saved;
use lectern_core::facade::input::{Destination, SaveTo};
use lectern_core::facade::state::{Account, Network, Status, Token};
use lectern_core::facade::FacadeError;
use lectern_core::instapaper::fake::FakeInstapaper;
use lectern_core::library::types::Residence;
use lectern_core::secrets::Secret;
use relm4::gtk::gdk::{Key, ModifierType};
use relm4::gtk::prelude::*;
use relm4::{adw, gtk};

use super::*;
use crate::contract::{Button, Notice, View};
use crate::core::words;
use crate::testing::display::{press, start_application, wait_until};
use crate::testing::fixture::{sample, Fixture, Notices};
use crate::testing::scripted::Script;
use crate::testing::widget_inspection::{
    find_all_descendants_by_type, find_descendant_by_css_class, find_descendant_by_type,
};
use crate::testing::ComponentTester;

// --- The rig --------------------------------------------------------------------

/// The button in a window, as the list has it, with the toasts it said.
pub(super) struct Rig {
    tester: ComponentTester<Save>,
    pub(super) window: gtk::ApplicationWindow,
    notices: Notices,
    script: Arc<Script>,
    /// Last, so that it drops after the window and the screen.
    fixture: Fixture,
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.window.destroy();
    }
}

/// A screen on a scripted door in front of a real core, which says `status`.
pub(super) fn rig(status: Status) -> Rig {
    let rig = rig_on(Fixture::with_library());
    *rig.script.status.lock().expect("a lock") = Some(status);
    // The screen reads it when it opens, and a reload reads it too.
    rig
}

fn rig_on(fixture: Fixture) -> Rig {
    start_application();
    let (core, script) = fixture.scripted();
    let (toasts, notices) = Notices::collect();
    let tester = ComponentTester::<Save>::launch(Init {
        services: Services { core, toasts },
    });
    let window = gtk::ApplicationWindow::new(&start_application());
    window.set_child(Some(tester.widget()));
    window.present();
    wait_until("the window", || window.is_mapped());
    Rig {
        tester,
        window,
        notices,
        script,
        fixture,
    }
}

pub(super) fn connected(sync: bool, token: Token) -> Status {
    Status {
        account: Account::Connected {
            username: Some("helena.varga@example.org".to_owned()),
            sync,
            last_sync: Some(jiff::Timestamp::now()),
            token,
        },
        ..Status::nothing()
    }
}

pub(super) fn working() -> Status {
    connected(true, Token::Working)
}

impl Rig {
    pub(super) fn popover(&self) -> gtk::Popover {
        self.tester.widget().popover().expect("the popover")
    }

    fn entry(&self) -> gtk::Entry {
        find_descendant_by_type(&self.popover()).expect("the entry")
    }

    pub(super) fn split(&self) -> adw::SplitButton {
        find_descendant_by_type(&self.popover()).expect("the split button")
    }

    /// The plain Save: the button whose parent is the row of the popover, not
    /// the one inside the split button.
    fn plain(&self) -> gtk::Button {
        find_all_descendants_by_type::<gtk::Button>(&self.popover())
            .into_iter()
            .find(|button| {
                button.parent().is_some_and(|parent| {
                    parent.is::<gtk::Box>() && parent.halign() == gtk::Align::End
                })
            })
            .expect("the plain Save")
    }

    fn caption_label(&self) -> gtk::Label {
        find_descendant_by_css_class(&self.popover(), "save-caption")
            .and_downcast()
            .expect("the caption")
    }

    /// The line under the entry, when it shows.
    fn caption(&self) -> Option<String> {
        let label = self.caption_label();
        label.is_visible().then(|| label.label().to_string())
    }

    /// What the person sees as Save: the split button, the plain one, or none.
    fn form(&self) -> Form {
        match (self.split().is_visible(), self.plain().is_visible()) {
            (true, false) => Form::Split,
            (false, true) => Form::Plain,
            both => panic!("the form of Save is one or the other: {both:?}"),
        }
    }

    /// Ctrl+N, or the "+" button: the window fires the action and the list
    /// hands it on.
    pub(super) fn open(&self) {
        self.tester.send_input(Input::Action(Id::SaveArticle));
        wait_until("the popover", || self.popover().is_mapped());
        self.settle();
    }

    fn settle(&self) {
        self.tester.process_events();
    }

    pub(super) fn type_address(&self, text: &str) {
        self.entry().set_text(text);
        self.settle();
    }

    fn save_enabled(&self) -> bool {
        match self.form() {
            Form::Split => self.split().is_sensitive(),
            Form::Plain => self.plain().is_sensitive(),
        }
    }

    fn press_save(&self) {
        match self.form() {
            Form::Split => self.split().emit_by_name::<()>("clicked", &[]),
            Form::Plain => self.plain().emit_clicked(),
        }
        self.settle();
    }

    pub(super) fn press_enter(&self) {
        self.entry().emit_activate();
        self.settle();
    }

    fn save_only_in_lectern(&self) {
        gtk::prelude::WidgetExt::activate_action(
            self.tester.widget(),
            "save.only-in-lectern",
            None,
        )
        .expect("the action of the menu");
        self.settle();
    }

    fn asked(&self) -> Vec<(String, SaveTo)> {
        self.script
            .on
            .save_url
            .asked()
            .into_iter()
            .map(|(address, to)| (address.as_str().to_owned(), to))
            .collect()
    }

    /// The toasts, after waiting for `count` of them.
    fn toasts(&self, count: usize) -> Vec<Notice> {
        self.notices.wait_for(count);
        self.notices.all()
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Form {
    Split,
    Plain,
}

const ALSO: &str = "Also goes to Instapaper";
const WAITS: &str = "Goes to Instapaper once it is connected again";

// --- The three forms ------------------------------------------------------------

#[gtk::test]
fn with_an_account_and_the_switch_on_save_is_a_split_button_with_its_caption() {
    let rig = rig(working());
    rig.open();

    assert_eq!(rig.form(), Form::Split);
    assert_eq!(rig.caption().as_deref(), Some(ALSO));
}

#[gtk::test]
fn with_a_token_that_stopped_the_caption_says_when_it_goes() {
    let rig = rig(connected(true, Token::Refused));
    rig.open();

    assert_eq!(rig.form(), Form::Split);
    assert_eq!(rig.caption().as_deref(), Some(WAITS));
}

#[gtk::test]
fn with_no_account_or_with_the_switch_off_save_is_plain_with_no_caption() {
    for status in [Status::nothing(), connected(false, Token::Working)] {
        let rig = rig(status);
        rig.open();

        assert_eq!(rig.form(), Form::Plain);
        assert_eq!(rig.caption(), None);
    }
}

#[gtk::test]
fn a_keyring_that_cannot_be_read_waits_like_a_token_that_stopped_and_the_network_changes_nothing() {
    let rig = rig(connected(
        true,
        Token::Unreadable(lectern_core::secrets::SecretError::Locked),
    ));
    rig.open();
    assert_eq!(rig.form(), Form::Split);
    assert_eq!(rig.caption().as_deref(), Some(WAITS));

    // Offline, or syncing, or never synced: the account is there and so is the
    // switch, so the save goes (when the network is back).
    let mut offline = working();
    offline.network = Network::Offline;
    let mut syncing = working();
    syncing.activity = lectern_core::facade::state::Activity::Receiving { read: 1, total: 4 };
    let mut never = working();
    if let Account::Connected { last_sync, .. } = &mut never.account {
        *last_sync = None;
    }
    for status in [offline, syncing, never] {
        rig.tester.send_input(Input::Core(Event::Status(status)));
        rig.settle();
        assert_eq!(rig.form(), Form::Split);
        assert_eq!(rig.caption().as_deref(), Some(ALSO));
    }
}

#[gtk::test]
fn a_reload_of_the_core_reads_the_state_again() {
    let rig = rig(Status::nothing());
    rig.open();
    assert_eq!(rig.form(), Form::Plain);

    *rig.script.status.lock().expect("a lock") = Some(working());
    rig.tester.send_input(Input::Core(Event::Reload));
    rig.settle();

    assert_eq!(rig.form(), Form::Split);
}

#[gtk::test]
fn the_form_is_read_again_each_time_the_popover_opens() {
    let rig = rig(Status::nothing());
    rig.open();
    assert_eq!(rig.form(), Form::Plain);
    rig.popover().popdown();
    wait_until("the popover to close", || !rig.popover().is_mapped());

    *rig.script.status.lock().expect("a lock") = Some(working());
    rig.open();

    assert_eq!(rig.form(), Form::Split);
    assert_eq!(rig.caption().as_deref(), Some(ALSO));
}

#[gtk::test]
fn the_form_follows_the_events_of_the_core_while_the_popover_is_open() {
    let rig = rig(working());
    rig.open();

    rig.tester
        .send_input(Input::Core(Event::Status(connected(true, Token::Refused))));
    rig.settle();
    assert_eq!(rig.caption().as_deref(), Some(WAITS));

    rig.tester
        .send_input(Input::Core(Event::Status(connected(false, Token::Working))));
    rig.settle();
    assert_eq!(rig.form(), Form::Plain);
    assert_eq!(rig.caption(), None);

    rig.tester.send_input(Input::Core(Event::Status(working())));
    rig.settle();
    assert_eq!(rig.form(), Form::Split);
    assert_eq!(rig.caption().as_deref(), Some(ALSO));
}

// --- The entry ------------------------------------------------------------------

#[gtk::test]
fn the_popover_opens_with_an_empty_entry_that_has_the_focus_and_the_clipboard_is_not_read() {
    let rig = rig(working());
    let display = gtk::gdk::Display::default().expect("a display");
    display
        .clipboard()
        .set_text("https://example.org/from-the-clipboard");

    rig.open();

    let entry = rig.entry();
    assert_eq!(entry.text(), "");
    assert_eq!(entry.placeholder_text().as_deref(), Some("Paste a link"));
    assert_eq!(
        entry.primary_icon_name().as_deref(),
        Some("globe-equator-symbolic")
    );
    // The focus is in the `GtkText` that the entry holds.
    wait_until("the focus", || {
        GtkWindowExt::focus(&rig.window).is_some_and(|focus| focus.is_ancestor(&entry))
    });
    assert!(!rig.save_enabled());
}

#[gtk::test]
fn save_stays_dimmed_until_the_entry_holds_a_web_address_in_both_forms() {
    for status in [working(), Status::nothing()] {
        let rig = rig(status);
        rig.open();

        for typed in ["", "   ", "not an address", "ftp://example.org/a", "word"] {
            rig.type_address(typed);
            assert!(!rig.save_enabled(), "{typed:?}");
        }
        for typed in [
            "https://example.org/a",
            "example.org/a",
            "  http://example.org  ",
        ] {
            rig.type_address(typed);
            assert!(rig.save_enabled(), "{typed:?}");
        }
        for typed in [
            "example.org/a b",
            "https://example.org/a\nhttps://example.org/b",
        ] {
            rig.type_address(typed);
            assert!(!rig.save_enabled(), "a blank inside is not an address");
        }
    }
}

#[gtk::test]
fn an_address_with_no_scheme_is_completed_with_https() {
    let rig = rig(Status::nothing());
    rig.open();
    rig.type_address("example.org/reading-list");

    rig.press_save();

    assert_eq!(
        rig.asked(),
        [(
            "https://example.org/reading-list".to_owned(),
            SaveTo::Synced
        )]
    );
}

#[gtk::test]
fn enter_on_what_is_not_an_address_marks_the_entry_says_so_and_saves_nothing() {
    let rig = rig(working());
    rig.open();
    rig.type_address("not an address");
    assert!(!rig.entry().has_css_class("error"), "no error before Enter");

    rig.press_enter();

    assert!(rig.entry().has_css_class("error"));
    assert_eq!(rig.caption().as_deref(), Some("Enter a web address"));
    assert!(rig.caption_label().has_css_class("error"));
    assert_eq!(rig.asked(), []);
    assert!(rig.popover().is_mapped(), "the popover stays");

    // Typing again takes the mark and the sentence away: the caption is back.
    rig.type_address("not an address yet");
    assert!(!rig.entry().has_css_class("error"));
    assert_eq!(rig.caption().as_deref(), Some(ALSO));
}

#[gtk::test]
fn enter_on_an_empty_entry_says_so_too_and_with_no_account_the_sentence_takes_the_caption_place() {
    let rig = rig(Status::nothing());
    rig.open();
    assert_eq!(rig.caption(), None);

    rig.press_enter();

    assert_eq!(rig.caption().as_deref(), Some("Enter a web address"));
    rig.type_address("example.org");
    assert_eq!(rig.caption(), None, "plain Save has no caption again");
}

// --- Saving ---------------------------------------------------------------------

#[gtk::test]
fn save_closes_the_popover_at_once_and_asks_the_core_for_a_synced_save() {
    let rig = rig(working());
    let held = rig.script.on.save_url.hold();
    rig.open();
    rig.type_address("https://example.org/a");

    rig.press_save();

    // The core has not answered, and the popover is already gone.
    wait_until("the popover to close", || !rig.popover().is_mapped());
    wait_until("the ask", || held.arrived() == 1);
    assert_eq!(
        rig.asked(),
        [("https://example.org/a".to_owned(), SaveTo::Synced)]
    );
    assert_eq!(rig.notices.all(), [], "the toast comes with the answer");
}

#[gtk::test]
fn enter_saves_the_same_as_the_button_does() {
    let rig = rig(working());
    rig.open();
    rig.type_address("example.org/a");

    rig.press_enter();

    assert_eq!(
        rig.asked(),
        [("https://example.org/a".to_owned(), SaveTo::Synced)]
    );
    wait_until("the popover to close", || !rig.popover().is_mapped());
}

#[gtk::test]
fn two_enters_in_a_row_save_once() {
    let rig = rig(working());
    let held = rig.script.on.save_url.hold();
    rig.open();
    rig.type_address("example.org/a");

    // Both arrive before the popover is seen to close.
    rig.entry().emit_activate();
    rig.entry().emit_activate();
    rig.settle();
    wait_until("the ask", || held.arrived() >= 1);
    rig.settle();

    assert_eq!(rig.script.on.save_url.times(), 1);
}

#[gtk::test]
fn after_a_save_the_popover_saves_again_when_it_opens_again() {
    let rig = rig(working());
    rig.open();
    rig.type_address("example.org/a");
    rig.press_save();
    wait_until("the popover to close", || !rig.popover().is_mapped());

    rig.open();
    rig.type_address("example.org/b");
    rig.press_save();

    assert_eq!(rig.script.on.save_url.times(), 2);
}

#[gtk::test]
fn save_only_in_lectern_asks_for_a_save_in_lectern_only() {
    let rig = rig(working());
    rig.open();
    rig.type_address("https://example.org/a");

    rig.save_only_in_lectern();

    assert_eq!(
        rig.asked(),
        [("https://example.org/a".to_owned(), SaveTo::LecternOnly)]
    );
    wait_until("the popover to close", || !rig.popover().is_mapped());
}

#[gtk::test]
fn the_menu_of_the_arrow_has_one_item_and_the_arrow_has_a_name() {
    let rig = rig(working());
    let split = rig.split();

    let menu = split.menu_model().expect("a menu");
    assert_eq!(menu.n_items(), 1);
    let label = menu
        .item_attribute_value(0, "label", None)
        .expect("a label");
    assert_eq!(
        label.get::<String>().as_deref(),
        Some("Save Only in Lectern")
    );
    assert_eq!(split.dropdown_tooltip(), "More Save Options");
}

#[gtk::test]
fn closing_the_popover_drops_what_was_typed_and_opening_it_again_starts_clean() {
    let rig = rig(working());
    rig.open();
    rig.type_address("example.org/a");
    rig.press_enter(); // nothing yet: Enter saves. A refused one comes next.
    wait_until("the popover to close", || !rig.popover().is_mapped());

    // A second time: type, and leave with Esc (the popover closes).
    rig.open();
    assert_eq!(rig.entry().text(), "", "a save leaves nothing behind");
    rig.type_address("not an address");
    rig.press_enter();
    assert!(rig.entry().has_css_class("error"));
    rig.popover().popdown();
    wait_until("the popover to close", || !rig.popover().is_mapped());
    rig.settle();

    assert_eq!(rig.entry().text(), "");
    rig.open();
    assert_eq!(rig.entry().text(), "");
    assert!(!rig.entry().has_css_class("error"));
    assert!(!rig.save_enabled());
    assert_eq!(rig.caption().as_deref(), Some(ALSO));
}

#[gtk::test]
fn a_refused_enter_on_an_empty_entry_does_not_come_back_when_it_opens_again() {
    // Nothing is typed, so closing changes no text and no event clears the mark.
    let rig = rig(working());
    rig.open();
    rig.press_enter();
    assert_eq!(rig.caption().as_deref(), Some("Enter a web address"));
    rig.popover().popdown();
    wait_until("the popover to close", || !rig.popover().is_mapped());
    rig.settle();

    rig.open();

    assert!(!rig.entry().has_css_class("error"));
    assert_eq!(rig.caption().as_deref(), Some(ALSO));
}

#[gtk::test]
fn a_save_that_the_core_refuses_is_a_toast_with_the_sentence_of_the_error() {
    let rig = rig(working());
    rig.script.on.save_url.fail(FacadeError::Offline);
    rig.open();
    rig.type_address("example.org/a");

    rig.press_save();

    assert_eq!(
        rig.toasts(1),
        [Notice::plain(words::sentence(&FacadeError::Offline))]
    );
}

/// What a save meets on a disk with no room: SQLite's `SQLITE_FULL`.
fn full_disk() -> FacadeError {
    FacadeError::Library(lectern_core::library::LibraryError::Sqlite { code: 13 })
}

#[gtk::test]
fn an_address_that_was_not_saved_is_in_the_entry_when_the_popover_opens_again() {
    let rig = rig(working());
    rig.script.on.save_url.fail(full_disk());
    rig.open();
    rig.type_address("example.org/a-long-address-to-type-again");
    rig.press_enter();
    rig.toasts(1);
    wait_until("the popover to close", || !rig.popover().is_mapped());

    rig.open();
    assert_eq!(
        rig.entry().text(),
        "https://example.org/a-long-address-to-type-again"
    );
    assert!(
        rig.entry().selection_bounds().is_some(),
        "typing replaces it"
    );
    // Enter tries it once more; once saved, it does not come back.
    rig.press_enter();
    assert_eq!(rig.script.on.save_url.times(), 2);
    rig.toasts(2);
    wait_until("the popover to close", || !rig.popover().is_mapped());
    rig.open();
    assert_eq!(rig.entry().text(), "");
}

#[gtk::test]
fn a_failure_that_comes_late_waits_for_what_is_being_typed() {
    let rig = rig(working());
    let held = rig.script.on.save_url.hold();
    rig.open();
    rig.type_address("example.org/first");
    rig.press_enter();
    wait_until("the popover to close", || !rig.popover().is_mapped());
    rig.open();
    rig.type_address("example.org/sec");

    held.fail(full_disk());
    rig.toasts(1);
    rig.settle();
    assert_eq!(
        rig.entry().text(),
        "example.org/sec",
        "nothing is written over"
    );

    rig.popover().popdown();
    wait_until("the popover to close", || !rig.popover().is_mapped());
    rig.open();
    assert_eq!(rig.entry().text(), "https://example.org/first");
}

#[gtk::test]
fn a_failure_that_finds_the_popover_open_and_empty_gives_the_address_back_at_once() {
    let rig = rig(working());
    let held = rig.script.on.save_url.hold();
    rig.open();
    rig.type_address("example.org/a");
    rig.press_enter();
    wait_until("the popover to close", || !rig.popover().is_mapped());
    rig.open();

    held.fail(full_disk());
    rig.toasts(1);
    rig.settle();

    assert_eq!(rig.entry().text(), "https://example.org/a");
    assert!(rig.save_enabled());
}

#[gtk::test]
fn the_keyboard_goes_back_to_where_ctrl_n_took_it_from() {
    let rig = rig(working());
    let row = gtk::Button::with_label("a row of the list");
    rig.window.set_child(gtk::Widget::NONE);
    let pane = gtk::Box::new(gtk::Orientation::Vertical, 0);
    pane.append(rig.tester.widget());
    pane.append(&row);
    rig.window.set_child(Some(&pane));
    let on_the_row = || GtkWindowExt::focus(&rig.window).as_ref() == Some(row.upcast_ref());

    // After a save, and after a popover that was given up.
    for save in [true, false] {
        row.grab_focus();
        rig.open();
        assert!(!on_the_row());
        if save {
            rig.type_address("example.org/a");
            rig.press_enter();
        } else {
            rig.popover().popdown();
        }
        wait_until("the popover to close", || !rig.popover().is_mapped());
        wait_until("the keyboard on the row", on_the_row);
    }

    // Enter and Ctrl+N in one turn: the word that the popover closed comes when
    // it is open again. The entry has the keyboard, and the row gets it when
    // the popover closes for good.
    rig.open();
    rig.type_address("example.org/b");
    rig.entry().emit_activate();
    rig.tester.send_input(Input::Action(Id::SaveArticle));
    rig.settle();
    assert!(rig.popover().is_mapped());
    assert!(GtkWindowExt::focus(&rig.window).is_some_and(|focus| focus.is_ancestor(&rig.entry())));
    rig.popover().popdown();
    wait_until("the keyboard on the row", on_the_row);
}

#[gtk::test]
fn the_enter_of_a_keyboard_reaches_the_entry_and_escape_closes() {
    let rig = rig(working());
    rig.open();
    rig.type_address("not an address");

    press(Key::Return, ModifierType::empty());
    assert_eq!(rig.caption().as_deref(), Some("Enter a web address"));
    press(Key::Escape, ModifierType::empty());
    wait_until("the popover to close", || !rig.popover().is_mapped());
    assert_eq!(rig.asked(), []);

    rig.open();
    rig.type_address("example.org/a");
    press(Key::KP_Enter, ModifierType::empty());
    wait_until("the popover to close", || !rig.popover().is_mapped());
    assert_eq!(rig.script.on.save_url.times(), 1);
}

#[gtk::test]
fn a_refused_enter_is_told_to_a_screen_reader() {
    let rig = rig(working());
    let invalid = || gtk::test_accessible_has_state(&rig.entry(), gtk::AccessibleState::Invalid);
    assert!(gtk::test_accessible_has_relation(
        &rig.entry(),
        gtk::AccessibleRelation::DescribedBy
    ));
    rig.open();
    rig.type_address("not an address");
    assert!(!invalid());

    rig.press_enter();

    assert!(invalid());
    let said: Vec<String> = announce::said().into_iter().map(|(text, _)| text).collect();
    assert_eq!(said, ["Enter a web address"]);
    rig.type_address("not an address yet");
    assert!(!invalid());
}

#[gtk::test]
fn ctrl_n_and_the_button_open_the_popover() {
    let rig = rig(Status::nothing());
    assert!(!rig.popover().is_mapped());

    rig.open();
    assert!(rig.popover().is_mapped());
    rig.popover().popdown();
    wait_until("the popover to close", || !rig.popover().is_mapped());

    // The "+" button is a menu button: a click opens it the same way.
    rig.tester.widget().popup();
    wait_until("the popover", || rig.popover().is_mapped());
}

#[gtk::test]
fn the_button_has_a_name_a_tooltip_and_the_key() {
    let rig = rig(Status::nothing());
    let button = rig.tester.widget();

    assert_eq!(button.icon_name().as_deref(), Some("list-add-symbolic"));
    let tip = button.tooltip_markup().expect("a tooltip");
    assert!(tip.contains("Save an Article"), "{tip}");
    assert!(tip.contains("Ctrl+N"), "{tip}");
    assert!(gtk::test_accessible_has_property(
        button,
        gtk::AccessibleProperty::Label
    ));
}

#[gtk::test]
fn the_arrow_of_save_has_a_name_for_a_screen_reader_as_well_as_a_tooltip() {
    // The split button of an account that is connected: its arrow is a menu
    // button of its own, and the toggle inside it is what a reader meets.
    let rig = rig(connected(true, Token::Working));
    rig.open();
    let arrow = find_descendant_by_type::<gtk::MenuButton>(&rig.split()).expect("the arrow");

    assert!(gtk::test_accessible_has_property(
        &arrow,
        gtk::AccessibleProperty::Label
    ));
    let toggle = arrow.first_child().expect("the toggle inside");
    assert!(gtk::test_accessible_has_property(
        &toggle,
        gtk::AccessibleProperty::Label
    ));
}

// --- The toasts follow the answer of the core ------------------------------------

#[gtk::test]
fn a_new_article_that_lives_only_in_lectern_says_so_even_when_save_was_pressed() {
    // No account: Save is plain, the core keeps the article here, and the
    // toast is not "Article saved".
    let rig = rig_on(Fixture::new());
    rig.open();
    rig.type_address("https://example.org/new");

    rig.press_save();

    let notices = rig.toasts(1);
    assert_eq!(notices[0].text, "Article saved in Lectern");
    assert!(matches!(notices[0].button, Some(Button::Undo(_))));
    assert_eq!(
        rig.asked(),
        [("https://example.org/new".to_owned(), SaveTo::Synced)]
    );
}

#[gtk::test]
fn a_new_article_on_instapaper_says_article_saved_with_undo_that_the_core_can_do() {
    let rig = rig_on(Fixture::new());
    connect(&rig, true);
    *rig.script.status.lock().expect("a lock") = Some(working());
    rig.open();
    rig.type_address("https://example.org/new");

    rig.press_save();

    let notices = rig.toasts(1);
    assert_eq!(notices[0].text, "Article saved");
    let Some(Button::Undo(undo)) = notices[0].button.clone() else {
        panic!("the toast has an Undo: {:?}", notices[0]);
    };
    // The scripted door keeps its own list of undos: ask the core itself.
    assert!(rig.fixture.core().can_undo(undo));
}

#[gtk::test]
fn an_address_that_is_already_there_is_not_moved_and_its_toast_shows_it() {
    let rig = rig_on(Fixture::with_library());
    let inbox = rig.fixture.row(sample::PLAIN).item.id;
    let archive = rig.fixture.row(sample::FINISHED_LONG_TITLE).item.id;
    let work = rig.fixture.folder(sample::WORK);
    let in_work = rig.fixture.row(sample::IN_THE_WORK_FOLDER).item.id;

    let cases = [
        (
            "https://slowriver.example.org/patience",
            "Already in Inbox",
            inbox,
            View::Inbox,
        ),
        (
            "lighthouses.example.net/keepers",
            "Already in the Archive",
            archive,
            View::Archive,
        ),
        (
            "https://trains.example.org/field-notes",
            "Already in Work",
            in_work,
            View::Folder(work.id),
        ),
    ];
    for (count, (address, text, item, view)) in cases.into_iter().enumerate() {
        rig.open();
        rig.type_address(address);
        rig.press_save();
        let notices = rig.toasts(count + 1);
        assert_eq!(
            notices[count],
            Notice::with_show(text, item, view),
            "{address}"
        );
        wait_until("the popover to close", || !rig.popover().is_mapped());
    }
    assert_eq!(rig.fixture.rows().len(), 9, "nothing was added or moved");
}

#[test]
fn the_words_of_a_toast_are_the_ones_of_the_core_answer() {
    use lectern_core::facade::row::Placed;

    let place = |destination, folder: Option<&str>| Saved::Already {
        item: ItemId(3),
        place: Placed {
            destination,
            folder: folder.map(str::to_owned),
        },
    };
    let folder = FolderId(4);
    assert_eq!(
        notices::of(&place(
            Destination::Folder(folder),
            Some("Tom & <b>Jerry</b>")
        )),
        Notice::with_show(
            "Already in Tom & <b>Jerry</b>",
            ItemId(3),
            View::Folder(folder)
        ),
        "a title is text and not markup"
    );
    assert_eq!(
        notices::of(&place(Destination::Folder(folder), None)).text,
        "Already in a folder"
    );
}

// --- Nothing goes to Instapaper that was not asked to go -------------------------

use crate::contract::{FolderId, ItemId};

/// Connects the fixture's real core to the fake Instapaper, with the switch as
/// asked. The core is offline again afterwards, as every core of a test is, so
/// what these tests prove is what the core decided for the article (where it
/// lives, and whether a change waits to go), not a call that never could leave.
fn connect(rig: &Rig, sync: bool) {
    let core = rig.tester.model().services.core.clone();
    // Connecting needs the network. The core goes offline again before the
    // test saves, so that no cycle of its own asks the fake anything.
    core.set_network(Network::Online);
    rig.fixture.run(async {
        core.connect(Secret::new(FakeInstapaper::TOKEN))
            .await
            .expect("a connection");
        core.set_sync(sync).await.expect("the switch");
    });
    core.set_network(Network::Offline);
}

/// How many changes wait to be sent to Instapaper.
fn waiting(rig: &Rig) -> u64 {
    rig.tester.model().services.core.status().waiting
}

/// A save through the screen, on a real core: the toast and the calls.
fn saved_through_the_screen(rig: &Rig, only_here: bool) -> String {
    rig.open();
    rig.type_address("https://example.org/a-new-one");
    if only_here {
        rig.save_only_in_lectern();
    } else {
        rig.press_save();
    }
    rig.toasts(1)[0].text.clone()
}

#[gtk::test]
fn with_the_switch_off_nothing_goes_to_instapaper() {
    let rig = rig_on(Fixture::new());
    connect(&rig, false);
    // The screen reads the real status: no scripted one.
    rig.open();
    assert_eq!(
        rig.form(),
        Form::Plain,
        "the switch is off: nowhere else to save to"
    );
    rig.popover().popdown();
    wait_until("the popover to close", || !rig.popover().is_mapped());

    let toast = saved_through_the_screen(&rig, false);

    assert_eq!(toast, "Article saved in Lectern");
    assert_eq!(waiting(&rig), 0, "nothing is queued to go");
    let item = rig.fixture.run(async {
        let core = rig.tester.model().services.core.clone();
        let address = Address::parse("https://example.org/a-new-one").expect("an address");
        core.item_for_address(&address).await
    });
    let item = item
        .expect("the query")
        .expect("the article is in the library");
    assert_eq!(
        item.residence,
        lectern_core::library::types::Residence::Local,
        "it lives only in Lectern"
    );
}

#[gtk::test]
fn save_only_in_lectern_sends_nothing_to_instapaper_even_with_the_switch_on() {
    let rig = rig_on(Fixture::new());
    connect(&rig, true);
    rig.open();
    assert_eq!(rig.form(), Form::Split);
    rig.popover().popdown();
    wait_until("the popover to close", || !rig.popover().is_mapped());

    let toast = saved_through_the_screen(&rig, true);

    assert_eq!(toast, "Article saved in Lectern");
    assert_eq!(waiting(&rig), 0, "nothing is queued to go");
    let item = rig.fixture.run(async {
        let core = rig.tester.model().services.core.clone();
        let address = Address::parse("https://example.org/a-new-one").expect("an address");
        core.item_for_address(&address).await
    });
    let item = item
        .expect("the query")
        .expect("the article is in the library");
    assert_eq!(
        item.residence,
        lectern_core::library::types::Residence::Local
    );
}

#[gtk::test]
fn with_the_switch_on_plain_save_lives_on_instapaper_which_is_what_the_two_rules_above_keep_apart()
{
    let rig = rig_on(Fixture::new());
    connect(&rig, true);

    let toast = saved_through_the_screen(&rig, false);

    assert_eq!(toast, "Article saved");
    // The status that the core publishes comes a moment after the toast.
    wait_until("this one queued to go", || waiting(&rig) == 1);
    let item = rig.fixture.run(async {
        let core = rig.tester.model().services.core.clone();
        let address = Address::parse("https://example.org/a-new-one").expect("an address");
        core.item_for_address(&address).await
    });
    assert_eq!(
        item.expect("the query").expect("in the library").residence,
        lectern_core::library::types::Residence::Instapaper
    );
}

#[gtk::test]
fn what_is_typed_never_reaches_a_log_or_an_error_as_text_of_the_screen() {
    // The only places the screen holds the address are the entry and the
    // `Address` it passes on: its own `Debug` says nothing of it.
    let address = Address::parse("https://example.org/private-token-123").expect("an address");
    assert!(!format!("{:?}", Input::Typed(Some(address))).contains("private"));
}

// --- What failed in Lectern stays in Lectern ---------------------------------------

/// A save that fails, then the popover opens again with the address back.
fn failed_once(rig: &Rig, only_here: bool) {
    rig.script.on.save_url.fail(full_disk());
    rig.open();
    rig.type_address("https://example.org/a-new-one");
    if only_here {
        rig.save_only_in_lectern();
    } else {
        rig.press_save();
    }
    rig.toasts(1);
    wait_until("the popover to close", || !rig.popover().is_mapped());
    rig.open();
    assert_eq!(rig.entry().text(), "https://example.org/a-new-one");
}

#[gtk::test]
fn an_address_that_failed_under_save_only_in_lectern_never_goes_to_instapaper_on_the_next_enter() {
    let rig = rig_on(Fixture::new());
    connect(&rig, true);

    failed_once(&rig, true);
    // The form is the one of "nowhere else to save to".
    assert_eq!(rig.form(), Form::Plain);
    assert_eq!(rig.caption(), None);
    rig.press_enter();

    let toasts = rig.toasts(2);
    assert_eq!(toasts[1].text, "Article saved in Lectern");
    assert_eq!(
        rig.asked().last().map(|(_, to)| *to),
        Some(SaveTo::LecternOnly)
    );
    assert_eq!(waiting(&rig), 0, "nothing is queued to go");
    assert_eq!(residence_of_the_new_one(&rig), Residence::Local);
}

#[gtk::test]
fn the_plain_save_of_a_returned_local_address_also_stays_in_lectern() {
    let rig = rig_on(Fixture::new());
    connect(&rig, true);

    failed_once(&rig, true);
    rig.press_save();

    assert_eq!(rig.toasts(2)[1].text, "Article saved in Lectern");
    assert_eq!(waiting(&rig), 0);
}

#[gtk::test]
fn an_address_that_failed_under_plain_save_goes_where_save_goes_which_is_the_control() {
    let rig = rig_on(Fixture::new());
    connect(&rig, true);

    failed_once(&rig, false);
    assert_eq!(rig.form(), Form::Split);
    assert_eq!(rig.caption().as_deref(), Some(ALSO));
    rig.press_enter();

    assert_eq!(rig.toasts(2)[1].text, "Article saved");
    assert_eq!(rig.asked().last().map(|(_, to)| *to), Some(SaveTo::Synced));
    // The status that the core publishes comes a moment after the toast.
    wait_until("this one queued to go", || waiting(&rig) == 1);
    assert_eq!(residence_of_the_new_one(&rig), Residence::Instapaper);
}

#[gtk::test]
fn the_form_follows_the_account_again_when_the_text_changes_or_the_popover_closes() {
    let rig = rig_on(Fixture::new());
    connect(&rig, true);
    failed_once(&rig, true);
    assert_eq!(rig.form(), Form::Plain);

    // The person types another address: the form is the account's.
    rig.type_address("example.org/another");
    assert_eq!(rig.form(), Form::Split);
    assert_eq!(rig.caption().as_deref(), Some(ALSO));
    rig.press_enter();
    assert_eq!(rig.toasts(2)[1].text, "Article saved");

    // And a failure that is given up with the popover leaves nothing pinned.
    rig.open();
    assert_eq!(rig.form(), Form::Split);
}

#[gtk::test]
fn what_failed_in_lectern_stays_there_when_its_text_is_written_again() {
    let rig = rig(working());
    failed_once(&rig, true);

    rig.type_address("https://example.org/a-new");
    assert_eq!(rig.form(), Form::Split, "another address is another save");
    rig.type_address("example.org/a-new-one");
    assert_eq!(rig.form(), Form::Plain, "the same address, the same choice");
    rig.press_enter();

    assert_eq!(
        rig.asked().last().map(|(_, to)| *to),
        Some(SaveTo::LecternOnly)
    );
}

#[gtk::test]
fn closing_the_popover_forgets_that_an_address_was_for_lectern_only() {
    let rig = rig(working());
    failed_once(&rig, true);
    rig.popover().popdown();
    wait_until("the popover to close", || !rig.popover().is_mapped());
    rig.settle();

    rig.open();
    rig.type_address("https://example.org/a-new-one");

    assert_eq!(rig.form(), Form::Split);
    assert_eq!(rig.caption().as_deref(), Some(ALSO));
}

#[gtk::test]
fn the_choice_holds_when_the_popover_closes_and_opens_in_one_turn() {
    // The word that the old text went comes after the address is back.
    let rig = rig(working());
    let held = rig.script.on.save_url.hold();
    rig.open();
    rig.type_address("https://example.org/a-new-one");
    rig.save_only_in_lectern();
    wait_until("the popover to close", || !rig.popover().is_mapped());
    rig.open();
    rig.type_address("example.org/another");
    held.fail(full_disk());
    rig.toasts(1);
    rig.settle();

    rig.popover().popdown();
    rig.tester.widget().popup();
    rig.settle();

    assert_eq!(rig.entry().text(), "https://example.org/a-new-one");
    assert_eq!(rig.form(), Form::Plain);
    rig.press_enter();
    assert_eq!(
        rig.asked().last().map(|(_, to)| *to),
        Some(SaveTo::LecternOnly)
    );
}

#[gtk::test]
fn each_address_that_failed_comes_back_with_its_own_choice() {
    let rig = rig(working());
    let held = rig.script.on.save_url.hold();
    let failed = [
        ("https://example.org/here", SaveTo::LecternOnly),
        ("https://example.org/there", SaveTo::Synced),
    ];
    for (address, to) in failed {
        rig.open();
        rig.type_address(address);
        if to == SaveTo::LecternOnly {
            rig.save_only_in_lectern();
        } else {
            rig.press_save();
        }
        wait_until("the popover to close", || !rig.popover().is_mapped());
    }
    held.fail(full_disk());
    held.fail(full_disk());
    rig.toasts(2);

    for (address, to) in failed {
        rig.open();
        rig.press_enter();
        assert_eq!(rig.asked().last(), Some(&(address.to_owned(), to)));
        wait_until("the popover to close", || !rig.popover().is_mapped());
    }
}

fn residence_of_the_new_one(rig: &Rig) -> Residence {
    let core = rig.tester.model().services.core.clone();
    let address = Address::parse("https://example.org/a-new-one").expect("an address");
    rig.fixture
        .run(async { core.item_for_address(&address).await })
        .expect("the query")
        .expect("in the library")
        .residence
}
