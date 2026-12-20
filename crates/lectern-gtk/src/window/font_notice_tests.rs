// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The notices of the fonts through the whole window (TAR-105): the button of
//! a removal brings the font back, Ctrl+Z does the same while that notice
//! shows and only then, and the button of a missing font goes to the settings
//! of the reading.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use lectern_core::reader::fonts::{FontEntry, FontSource, RemovedFont};
use lectern_core::reader::settings::FontFamily;
use relm4::gtk;
use relm4::gtk::prelude::*;

use super::tests::window_of;
use super::*;
use crate::testing::display::{press, settle, wait_until};
use crate::testing::fixture::Fixture;
use crate::testing::scripted_reader::ReaderScript;
use crate::testing::ComponentTester;

fn removed(name: &str) -> RemovedFont {
    RemovedFont {
        entry: FontEntry {
            family: FontFamily::new(name).expect("a family"),
            source: FontSource::Installed,
        },
        position: 0,
        text_font: true,
        heading_font: false,
        code_font: false,
    }
}

fn open_with_reader() -> (ComponentTester<Window>, Arc<ReaderScript>) {
    let fixture = Fixture::new();
    let (core, _library, reader) = fixture.scripted_reader();
    reader.on.restore_font.answer(());
    (super::tests::open_on(core, fixture), reader)
}

/// Says the notice and waits until the window shows it.
fn say(shell: &ComponentTester<Window>, notice: Notice) {
    let text = notice.text.clone();
    shell.send_input(Msg::Notice(notice));
    wait_until("the toast", || {
        shell.process_events();
        shell
            .model()
            .showing
            .as_ref()
            .is_some_and(|showing| showing.said == text)
    });
}

/// Presses the button of the toast that shows, as a click does.
fn press_the_button(shell: &ComponentTester<Window>) {
    let toast = shell
        .model()
        .showing
        .as_ref()
        .expect("a toast")
        .toast
        .clone();
    toast.emit_by_name::<()>("button-clicked", &[]);
}

fn names(reader: &ReaderScript) -> Vec<String> {
    reader
        .on
        .restore_font
        .asked()
        .iter()
        .map(|removed| removed.entry.family.as_str().to_owned())
        .collect()
}

#[gtk::test]
fn the_button_of_a_removal_brings_that_font_back_and_closes_the_toast() {
    let (shell, reader) = open_with_reader();
    say(
        &shell,
        Notice::with_restore_font("“Noto Serif” removed", removed("Noto Serif")),
    );
    assert_eq!(
        shell
            .model()
            .showing
            .as_ref()
            .map(|it| it.toast.button_label()),
        Some(Some(Id::Undo.label().into())),
        "the button says Undo"
    );
    press_the_button(&shell);
    wait_until("the font asked back", || {
        shell.process_events();
        names(&reader) == ["Noto Serif"]
    });
    wait_until("the toast gone", || {
        shell.process_events();
        shell.model().showing.is_none()
    });
}

#[gtk::test]
fn ctrl_z_brings_the_font_back_while_its_notice_shows_and_not_after() {
    let (shell, reader) = open_with_reader();
    say(
        &shell,
        Notice::with_restore_font("“Noto Serif” removed", removed("Noto Serif")),
    );
    press(gtk::gdk::Key::z, gtk::gdk::ModifierType::CONTROL_MASK);
    wait_until("the font asked back", || {
        shell.process_events();
        names(&reader) == ["Noto Serif"]
    });
    wait_until("the toast gone", || {
        shell.process_events();
        shell.model().showing.is_none()
    });
    // The notice is gone: the same keys do not bring it back twice.
    press(gtk::gdk::Key::z, gtk::gdk::ModifierType::CONTROL_MASK);
    settle();
    shell.process_events();
    assert_eq!(names(&reader), ["Noto Serif"]);
}

#[gtk::test]
fn ctrl_z_with_no_font_notice_does_not_touch_the_fonts() {
    let (shell, reader) = open_with_reader();
    press(gtk::gdk::Key::z, gtk::gdk::ModifierType::CONTROL_MASK);
    settle();
    shell.process_events();
    assert!(names(&reader).is_empty());
    say(&shell, Notice::plain("Something else"));
    press(gtk::gdk::Key::z, gtk::gdk::ModifierType::CONTROL_MASK);
    settle();
    shell.process_events();
    assert!(
        names(&reader).is_empty(),
        "a plain notice has nothing to bring back"
    );
}

#[gtk::test]
fn after_two_removals_undo_brings_back_the_second_only() {
    let (shell, reader) = open_with_reader();
    say(
        &shell,
        Notice::with_restore_font("“Noto Serif” removed", removed("Noto Serif")),
    );
    say(
        &shell,
        Notice::with_restore_font("“Fira Code” removed", removed("Fira Code")),
    );
    press(gtk::gdk::Key::z, gtk::gdk::ModifierType::CONTROL_MASK);
    wait_until("the font asked back", || {
        shell.process_events();
        !names(&reader).is_empty()
    });
    settle();
    assert_eq!(
        names(&reader),
        ["Fira Code"],
        "the first notice is gone with its button"
    );
}

#[gtk::test]
fn the_button_of_a_missing_font_opens_the_reading_settings() {
    let (shell, _reader) = open_with_reader();
    let window = window_of(&shell);
    let opened = Rc::new(Cell::new(0));
    let action = gtk::gio::SimpleAction::new("reading-settings", None);
    action.connect_activate({
        let opened = Rc::clone(&opened);
        move |_, _| opened.set(opened.get() + 1)
    });
    window.add_action(&action);
    say(
        &shell,
        Notice::with_choose_font("“Vollkorn” is missing; showing Literata"),
    );
    assert_eq!(
        shell
            .model()
            .showing
            .as_ref()
            .map(|it| it.toast.button_label()),
        Some(Some("Choose Font…".into()))
    );
    press_the_button(&shell);
    wait_until("the settings", || {
        shell.process_events();
        opened.get() == 1
    });
}

#[gtk::test]
fn the_button_of_a_missing_font_with_no_article_open_does_nothing_and_does_not_break() {
    let (shell, _reader) = open_with_reader();
    say(
        &shell,
        Notice::with_choose_font("“Vollkorn” is missing; showing Literata"),
    );
    press_the_button(&shell);
    settle();
    shell.process_events();
    say(&shell, Notice::plain("Still alive"));
}
