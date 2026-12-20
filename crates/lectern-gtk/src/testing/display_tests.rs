// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Proofs of the helpers of [`super::display`] and of what the headless display
//! does that the suite depends on. A helper that is wrong makes every other test
//! wrong, and only sometimes, so each rule has its own test.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use adw::prelude::*;
use relm4::{adw, gtk};

use super::display::{
    close_all_windows, press, press_to, resize, run_for, settle_for, start_application,
    wait_for_frames, wait_until, with_animations, CloseWindows,
};

fn window_with(child: &impl IsA<gtk::Widget>) -> adw::ApplicationWindow {
    let app = start_application();
    let window = adw::ApplicationWindow::builder()
        .application(&app)
        .content(child)
        .build();
    window.present();
    window
}

#[gtk::test]
fn the_animations_are_off_and_a_test_that_needs_them_turns_them_on_for_itself() {
    let settings = gtk::Settings::default().expect("the settings");
    start_application();
    assert!(!settings.is_gtk_enable_animations());
    {
        let _animated = with_animations();
        assert!(settings.is_gtk_enable_animations());
    }
    assert!(!settings.is_gtk_enable_animations());
}

#[gtk::test]
fn a_toast_replaced_after_it_was_on_screen_does_not_bring_the_display_down() {
    // With the animations on, this makes `gtk4-broadwayd` abort every time
    // (`append_node_ops: assertion failed: (!reused_node->consumed)`).
    let _windows = CloseWindows;
    let overlay = adw::ToastOverlay::new();
    overlay.set_child(Some(&gtk::Label::new(Some("content"))));
    let window = window_with(&overlay);
    resize(&window, 800, 600);
    for text in ["first", "second", "third"] {
        overlay.dismiss_all();
        let toast = adw::Toast::new(text);
        toast.set_timeout(0);
        overlay.add_toast(toast);
        run_for(Duration::from_millis(400));
        wait_for_frames(&window, 2);
    }
}

#[gtk::test]
fn a_key_typed_into_a_window_that_has_just_opened_is_typed() {
    // The display drops a key that comes before the window has the keyboard:
    // one in thirty windows on a machine that is busy.
    let _windows = CloseWindows;
    for round in 0..10 {
        let entry = gtk::Entry::new();
        let window = window_with(&entry);
        wait_until("the window", || window.is_mapped());
        entry.grab_focus();
        press(gtk::gdk::Key::a, gtk::gdk::ModifierType::empty());
        assert_eq!(entry.text(), "a", "round {round}");
        window.destroy();
    }
}

#[gtk::test]
fn a_key_typed_with_a_dialog_open_is_seen_in_the_dialog_at_once() {
    // The window never sees the key that goes to a dialog: the watch is on the
    // widget that has the focus. It used to wait ten seconds for each key.
    let _windows = CloseWindows;
    let window = window_with(&gtk::Label::new(Some("content")));
    resize(&window, 800, 600);
    let dialog = adw::PreferencesDialog::new();
    let page = adw::PreferencesPage::new();
    let group = adw::PreferencesGroup::new();
    let entry = adw::EntryRow::builder().title("Name").build();
    group.add(&entry);
    page.add(&group);
    dialog.add(&page);
    dialog.present(Some(&window));
    wait_until("the dialog", || dialog.is_mapped());
    // The dialog puts the focus where it wants it once it is on screen: ask
    // for ours after that, and wait for the focus to be there.
    wait_for_frames(&window, 2);
    entry.grab_focus();
    wait_until("the focus", || {
        dialog
            .focus()
            .is_some_and(|focus| focus.is_ancestor(&entry))
    });

    let started = Instant::now();
    for letter in [gtk::gdk::Key::a, gtk::gdk::Key::b, gtk::gdk::Key::c] {
        press(letter, gtk::gdk::ModifierType::empty());
    }
    assert_eq!(entry.text(), "abc");
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "three keys took {:?}",
        started.elapsed()
    );
}

#[gtk::test]
fn after_a_frame_what_the_frame_queued_has_run() {
    // An idle is the lowest priority of the loop: when the last frame that a
    // test waits for queues one, the wait is over before it runs, and the test
    // would look at the moment before its result. On a busy machine this is
    // what the cursor of an entry that was moved went through.
    let _windows = CloseWindows;
    let window = window_with(&gtk::Label::new(Some("content")));
    resize(&window, 800, 600);
    let ran = Rc::new(Cell::new(false));
    let flag = Rc::clone(&ran);
    let queued = Rc::new(Cell::new(false));
    let once = Rc::clone(&queued);
    window.add_tick_callback(move |_, _| {
        if !once.replace(true) {
            let flag = Rc::clone(&flag);
            gtk::glib::idle_add_local_once(move || flag.set(true));
        }
        gtk::glib::ControlFlow::Continue
    });
    wait_for_frames(&window, 1);
    assert!(
        queued.get(),
        "the frame that was waited for queued the idle"
    );
    assert!(ran.get());
}

/// A file of keys that no browser reads: what a key typed to it never reaches.
fn keys_nobody_reads() -> std::path::PathBuf {
    let path = std::env::temp_dir().join(format!("lectern-keys-nobody-{}", std::process::id()));
    std::fs::write(&path, "").expect("a file");
    path
}

#[gtk::test]
#[should_panic(expected = "gave up waiting for the key to reach a window")]
fn a_key_that_never_arrives_stops_the_test_and_says_so() {
    let _windows = CloseWindows;
    let window = window_with(&gtk::Entry::new());
    resize(&window, 800, 600);
    wait_until("the keyboard", || window.is_active());
    let keys = keys_nobody_reads();
    press_to(
        keys.as_os_str(),
        Duration::from_millis(300),
        0x61,
        gtk::gdk::ModifierType::empty(),
    );
}

#[gtk::test]
#[should_panic(expected = "gave up waiting for a window to have the keyboard")]
fn a_key_waits_for_a_window_to_have_the_keyboard_before_it_is_typed() {
    // A window that was never shown never has the keyboard: the key is not
    // written to the file at all, and the test is stopped on the first wait,
    // not on the second.
    let _windows = CloseWindows;
    let _never_shown = gtk::Window::new();
    let keys = keys_nobody_reads();
    press_to(
        keys.as_os_str(),
        Duration::from_millis(300),
        0x61,
        gtk::gdk::ModifierType::empty(),
    );
}

/// A timer that runs all the time, until this goes out of scope.
struct Ticking(Option<gtk::glib::SourceId>);

impl Drop for Ticking {
    fn drop(&mut self) {
        if let Some(source) = self.0.take() {
            source.remove();
        }
    }
}

#[gtk::test]
#[should_panic(expected = "the main loop is never quiet")]
fn a_loop_that_a_timer_keeps_awake_stops_the_test_and_says_so() {
    start_application();
    let _ticking = Ticking(Some(gtk::glib::timeout_add_local(
        Duration::from_millis(2),
        || gtk::glib::ControlFlow::Continue,
    )));

    settle_for(Duration::from_millis(500));
}

/// What a test saw of a toast of a dialog: how many times it was dismissed.
fn toast_in_a_dialog(
    timeout: u32,
) -> (
    adw::ApplicationWindow,
    adw::PreferencesDialog,
    adw::Toast,
    Rc<Cell<u32>>,
) {
    let window = window_with(&gtk::Label::new(Some("content")));
    resize(&window, 800, 600);
    let dialog = adw::PreferencesDialog::new();
    dialog.add(&adw::PreferencesPage::new());
    dialog.present(Some(&window));
    wait_until("the dialog", || dialog.is_mapped());
    let dismissed = Rc::new(Cell::new(0));
    let toast = adw::Toast::new("hello");
    toast.set_timeout(timeout);
    let counter = Rc::clone(&dismissed);
    toast.connect_dismissed(move |_| counter.set(counter.get() + 1));
    dialog.add_toast(toast.clone());
    (window, dialog, toast, dismissed)
}

#[gtk::test]
fn a_toast_of_a_dialog_is_dismissed_by_its_timeout_after_the_dialog_closed() {
    let _windows = CloseWindows;
    let (_window, dialog, _toast, dismissed) = toast_in_a_dialog(1);
    run_for(Duration::from_millis(200));
    dialog.force_close();
    wait_until("the dialog to close", || !dialog.is_mapped());
    assert_eq!(dismissed.get(), 0, "not yet: the timeout is one second");
    wait_until("the timeout", || dismissed.get() == 1);
}

#[gtk::test]
fn a_toast_of_a_dialog_is_dismissed_when_asked_after_the_dialog_closed() {
    let _windows = CloseWindows;
    let (_window, dialog, toast, dismissed) = toast_in_a_dialog(0);
    dialog.force_close();
    wait_until("the dialog to close", || !dialog.is_mapped());
    run_for(Duration::from_millis(300));
    assert_eq!(dismissed.get(), 0, "with no timeout it waits");
    toast.dismiss();
    wait_until("the dismissal", || dismissed.get() == 1);
}

#[gtk::test]
fn a_toast_of_a_dialog_is_dismissed_when_the_dialog_is_destroyed() {
    let _windows = CloseWindows;
    let (_window, dialog, _toast, dismissed) = toast_in_a_dialog(0);
    dialog.force_close();
    wait_until("the dialog to close", || !dialog.is_mapped());
    drop(dialog);
    wait_until("the dismissal", || dismissed.get() == 1);
}

#[gtk::test]
fn a_toast_with_no_timeout_in_a_closed_dialog_shows_again_when_it_opens_again() {
    let _windows = CloseWindows;
    let (window, dialog, _toast, dismissed) = toast_in_a_dialog(0);
    run_for(Duration::from_millis(300));
    dialog.force_close();
    wait_until("the dialog to close", || !dialog.is_mapped());
    dialog.present(Some(&window));
    wait_until("the dialog again", || dialog.is_mapped());
    let labels = RefCell::new(Vec::<gtk::Label>::new());
    wait_until("the toast on screen again", || {
        *labels.borrow_mut() = super::widget_inspection::find_all_descendants_by_type(&dialog);
        labels
            .borrow()
            .iter()
            .any(|label| label.text() == "hello" && label.is_mapped())
    });
    assert_eq!(dismissed.get(), 0);
    close_all_windows();
}
