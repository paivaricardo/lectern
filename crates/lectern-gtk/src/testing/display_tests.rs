// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Proofs of the helpers of [`super::display`] and of what the headless display
//! does that the suite depends on. A helper that is wrong makes every other test
//! wrong, and only sometimes, so each rule has its own test.

use std::cell::{Cell, RefCell};
use std::io::Write;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use adw::prelude::*;
use relm4::{adw, gtk};

use super::display::{
    close_all_windows, hold_to, press, press_to, press_together_to, process_time, processor_time,
    resize, run_for, settle_at_most, settle_for, start_application, wait_for_frames, wait_until,
    wait_while_it_works_by, with_animations, CloseWindows, Ears,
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
    let path = super::folder().join("keys-nobody");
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

// --- The ears of the keys written in one go --------------------------------------------

/// A window with an entry that has the focus, and a counter of what the entry
/// is sent: the presses and the releases of the capture phase.
fn entry_in_a_window() -> (
    adw::ApplicationWindow,
    gtk::Entry,
    Rc<Cell<u32>>,
    Rc<Cell<u32>>,
) {
    let entry = gtk::Entry::new();
    let window = window_with(&entry);
    resize(&window, 800, 600);
    wait_until("the keyboard", || window.is_active());
    entry.grab_focus();
    let (presses, releases) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let controller = gtk::EventControllerKey::new();
    controller.set_propagation_phase(gtk::PropagationPhase::Capture);
    let counter = Rc::clone(&presses);
    controller.connect_key_pressed(move |_, _, _, _| {
        counter.set(counter.get() + 1);
        gtk::glib::Propagation::Proceed
    });
    let counter = Rc::clone(&releases);
    controller.connect_key_released(move |_, _, _, _| counter.set(counter.get() + 1));
    entry.add_controller(controller);
    (window, entry, presses, releases)
}

/// A dialog that is over `window`, with an entry that has the focus.
fn dialog_with_an_entry(window: &adw::ApplicationWindow) -> adw::EntryRow {
    let dialog = adw::PreferencesDialog::new();
    let page = adw::PreferencesPage::new();
    let group = adw::PreferencesGroup::new();
    let entry = adw::EntryRow::builder().title("Name").build();
    group.add(&entry);
    page.add(&group);
    dialog.add(&page);
    dialog.present(Some(window));
    wait_until("the dialog", || dialog.is_mapped());
    // The dialog puts the focus where it wants it once it is on screen: ask
    // for ours after that, and wait for the focus to be there.
    wait_for_frames(window, 2);
    entry.grab_focus();
    wait_until("the focus", || {
        dialog
            .focus()
            .is_some_and(|focus| focus.is_ancestor(&entry))
    });
    entry
}

const A: gtk::gdk::Key = gtk::gdk::Key::a;
const NO_MODIFIER: gtk::gdk::ModifierType = gtk::gdk::ModifierType::empty();

#[gtk::test]
fn a_key_that_many_widgets_hear_is_counted_once_by_the_ears() {
    // The window, the entry and the text inside it all hear the key in the
    // capture phase: it is one key, and the ears say one.
    let _windows = CloseWindows;
    let (_window, entry, ..) = entry_in_a_window();
    let mut ears = Ears::on_the_windows(Duration::from_secs(20));
    press(A, NO_MODIFIER);
    ears.wait_for(1, 1);
    run_for(Duration::from_millis(200));
    assert_eq!(entry.text(), "a");
    assert_eq!(ears.presses.get(), 1, "one press");
    assert_eq!(ears.releases.get(), 1, "one release");
}

#[gtk::test]
fn two_presses_of_the_same_key_are_two_to_the_ears() {
    // The second event may be at the address of the first one that was freed:
    // what the ears keep of the last one makes them tell the two apart.
    let _windows = CloseWindows;
    let _held = entry_in_a_window();
    let mut ears = Ears::on_the_windows(Duration::from_secs(20));
    for _ in 0..5 {
        press(A, NO_MODIFIER);
    }
    ears.wait_for(5, 5);
    assert_eq!((ears.presses.get(), ears.releases.get()), (5, 5));
}

#[gtk::test]
fn a_held_key_is_a_press_a_repeat_for_each_and_one_release() {
    let _windows = CloseWindows;
    let (_window, entry, presses, releases) = entry_in_a_window();
    super::display::hold(A, NO_MODIFIER, 3);
    // Everything was heard when it returned: no more is waiting.
    assert_eq!(entry.text(), "aaaa");
    assert_eq!((presses.get(), releases.get()), (4, 1));
}

#[gtk::test]
fn keys_written_in_one_go_are_all_heard_when_the_call_returns() {
    let _windows = CloseWindows;
    let (_window, entry, presses, releases) = entry_in_a_window();
    super::display::press_together(&[
        (gtk::gdk::Key::a, NO_MODIFIER),
        (gtk::gdk::Key::b, NO_MODIFIER),
        (gtk::gdk::Key::c, NO_MODIFIER),
    ]);
    assert_eq!(entry.text(), "abc");
    assert_eq!((presses.get(), releases.get()), (3, 3));
}

#[gtk::test]
fn the_ears_hear_a_key_that_goes_to_a_dialog() {
    // The window does not hear what goes to a dialog (see `press`): a key held
    // or written in one go with a dialog open used to wait twenty seconds for
    // ears that were not there, and fail.
    let _windows = CloseWindows;
    let window = window_with(&gtk::Label::new(Some("content")));
    resize(&window, 800, 600);
    let entry = dialog_with_an_entry(&window);
    let started = Instant::now();
    super::display::press_together(&[
        (gtk::gdk::Key::a, NO_MODIFIER),
        (gtk::gdk::Key::b, NO_MODIFIER),
    ]);
    assert_eq!(entry.text(), "ab");
    super::display::hold(gtk::gdk::Key::x, NO_MODIFIER, 2);
    assert_eq!(entry.text(), "abxxx");
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "the keys took {:?}",
        started.elapsed()
    );
}

/// A browser that is slow: it takes the lines that are written to a file of
/// its own and gives each to the real one after `delay`, in order, as a machine
/// that is busy does. It stops when it goes out of scope.
struct SlowBrowser {
    keys: std::path::PathBuf,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl SlowBrowser {
    fn new(delay: Duration) -> Self {
        let keys = super::folder().join(format!("keys-slow-{}", std::process::id()));
        std::fs::write(&keys, "").expect("a file");
        let real = std::env::var_os("LECTERN_KEYS_FILE")
            .expect("no fake browser: run the test with `make test`");
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let (keys, stop) = (keys.clone(), Arc::clone(&stop));
            std::thread::spawn(move || {
                let mut taken = 0;
                while !stop.load(Ordering::Relaxed) {
                    let text = std::fs::read_to_string(&keys).unwrap_or_default();
                    let Some(line) = text.lines().nth(taken) else {
                        std::thread::sleep(Duration::from_millis(5));
                        continue;
                    };
                    std::thread::sleep(delay);
                    let mut file = std::fs::OpenOptions::new()
                        .append(true)
                        .open(&real)
                        .expect("the real file of the keys");
                    file.write_all(format!("{line}\n").as_bytes())
                        .expect("write the key");
                    taken += 1;
                }
            })
        };
        Self {
            keys,
            stop,
            thread: Some(thread),
        }
    }
}

impl Drop for SlowBrowser {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[gtk::test]
fn a_held_key_that_comes_late_is_waited_for_until_the_release_is_heard() {
    // Each line comes a third of a second after the one before. The call may
    // not return before the last of them: not after a fixed time, and not
    // after the keys that it counted by their presses alone.
    let _windows = CloseWindows;
    let (_window, entry, presses, releases) = entry_in_a_window();
    let browser = SlowBrowser::new(Duration::from_millis(300));
    hold_to(
        browser.keys.as_os_str(),
        Duration::from_secs(20),
        A,
        NO_MODIFIER,
        2,
    );
    assert_eq!(entry.text(), "aaa");
    assert_eq!((presses.get(), releases.get()), (3, 1));
}

#[gtk::test]
fn keys_in_one_go_that_come_late_are_waited_for_until_they_are_all_heard() {
    let _windows = CloseWindows;
    let (_window, entry, presses, releases) = entry_in_a_window();
    let browser = SlowBrowser::new(Duration::from_millis(400));
    press_together_to(
        browser.keys.as_os_str(),
        Duration::from_secs(20),
        &[(A, NO_MODIFIER), (gtk::gdk::Key::b, NO_MODIFIER)],
    );
    assert_eq!(entry.text(), "ab");
    assert_eq!((presses.get(), releases.get()), (2, 2));
}

#[gtk::test]
#[should_panic(expected = "gave up waiting for the windows to hear the keys")]
fn a_held_key_that_nobody_delivers_stops_the_test_and_says_so() {
    let _windows = CloseWindows;
    let _held = entry_in_a_window();
    let keys = keys_nobody_reads();
    hold_to(
        keys.as_os_str(),
        Duration::from_millis(300),
        A,
        NO_MODIFIER,
        3,
    );
}

#[gtk::test]
#[should_panic(expected = "gave up waiting for the windows to hear the keys")]
fn keys_in_one_go_that_nobody_delivers_stop_the_test_and_say_so() {
    let _windows = CloseWindows;
    let _held = entry_in_a_window();
    let keys = keys_nobody_reads();
    press_together_to(
        keys.as_os_str(),
        Duration::from_millis(300),
        &[(A, NO_MODIFIER), (A, NO_MODIFIER)],
    );
}

#[gtk::test]
#[should_panic(expected = "gave up waiting for a window to have the keyboard")]
fn a_held_key_waits_for_a_window_to_have_the_keyboard() {
    let _windows = CloseWindows;
    let _never_shown = gtk::Window::new();
    let keys = keys_nobody_reads();
    hold_to(
        keys.as_os_str(),
        Duration::from_millis(300),
        A,
        NO_MODIFIER,
        0,
    );
}

// --- The quiet of the loop -------------------------------------------------------------

#[gtk::test]
fn a_loop_with_nothing_to_do_is_quiet() {
    start_application();
    settle_for(Duration::from_secs(20));
    assert!(settle_at_most(Duration::from_secs(20)));
}

#[gtk::test]
fn a_timer_that_comes_due_in_the_silence_is_heard_before_the_loop_is_called_quiet() {
    // A process that was still while the machine was busy has not heard the
    // timers that came due: the first turn that finds nothing is not quiet.
    start_application();
    let came = Rc::new(Cell::new(false));
    let flag = Rc::clone(&came);
    gtk::glib::timeout_add_local_once(Duration::from_millis(20), move || flag.set(true));
    assert!(settle_at_most(Duration::from_secs(20)));
    assert!(came.get(), "the timer came before the loop was quiet");
}

#[gtk::test]
fn a_loop_that_never_goes_quiet_is_left_when_the_limit_passes() {
    start_application();
    let stop = Rc::new(Cell::new(false));
    let flag = Rc::clone(&stop);
    gtk::glib::timeout_add_local(Duration::from_millis(5), move || {
        if flag.get() {
            gtk::glib::ControlFlow::Break
        } else {
            gtk::glib::ControlFlow::Continue
        }
    });
    // Without a limit this would go on until the timer stops, and then say
    // that the loop is quiet.
    let end = Rc::clone(&stop);
    gtk::glib::timeout_add_local_once(Duration::from_secs(1), move || end.set(true));
    assert!(
        !settle_at_most(Duration::from_millis(100)),
        "a timer every 5 ms is not quiet"
    );
    stop.set(true);
    settle_for(Duration::from_secs(20));
}

// --- The clock of the processor --------------------------------------------------------

/// Uses the processor of this thread for `wall` of wall time.
fn burn(wall: Duration) {
    let end = Instant::now() + wall;
    let mut sum = 0_u64;
    while Instant::now() < end {
        for n in 0..10_000_u64 {
            sum = sum.wrapping_add(std::hint::black_box(n * n));
        }
    }
    std::hint::black_box(sum);
}

#[test]
fn the_processor_time_of_a_thread_is_the_time_it_worked_and_not_the_time_that_passed() {
    let before = processor_time().expect("the kernel counts it");
    std::thread::sleep(Duration::from_millis(300));
    let slept = processor_time()
        .expect("the kernel counts it")
        .saturating_sub(before);
    assert!(
        slept < Duration::from_millis(100),
        "a thread that slept for 300 ms used {slept:?}"
    );

    let (before, wall) = (
        processor_time().expect("the kernel counts it"),
        Instant::now(),
    );
    burn(Duration::from_millis(300));
    let worked = processor_time()
        .expect("the kernel counts it")
        .saturating_sub(before);
    let passed = wall.elapsed();
    assert!(
        worked <= passed + Duration::from_millis(20),
        "a thread cannot use more than the time that passed: {worked:?} in {passed:?}"
    );
    assert!(
        worked >= Duration::from_millis(10),
        "a thread that worked for 300 ms used {worked:?}"
    );
}

#[test]
fn the_processor_time_of_the_process_counts_every_thread_of_it() {
    let (process, thread) = (
        process_time().expect("the kernel counts it"),
        processor_time().expect("the kernel counts it"),
    );
    // The thread works until it had 100 ms of the processor, however long a busy
    // machine takes to give them.
    std::thread::spawn(|| {
        let start = processor_time().expect("the kernel counts it");
        while processor_time()
            .expect("the kernel counts it")
            .saturating_sub(start)
            < Duration::from_millis(100)
        {
            burn(Duration::from_millis(1));
        }
    })
    .join()
    .expect("a worker");
    let process = process_time()
        .expect("the kernel counts it")
        .saturating_sub(process);
    let thread = processor_time()
        .expect("the kernel counts it")
        .saturating_sub(thread);
    assert!(
        process >= Duration::from_millis(80),
        "a thread worked for 100 ms: the process used {process:?}"
    );
    assert!(
        process <= Duration::from_millis(600),
        "the ticks are hundredths of a second: {process:?}"
    );
    assert!(
        thread < Duration::from_millis(50),
        "the thread that waited used {thread:?}"
    );
}

#[test]
fn the_processor_time_of_the_process_counts_what_the_kernel_did_for_it() {
    // A thread that asks the kernel for things all the time works there, and
    // the time that the kernel gave to it as the system's is part of the
    // process's: the thread says how much it used, and the process says at
    // least that, to the tick.
    let process = process_time().expect("the kernel counts it");
    let thread = std::thread::spawn(|| {
        let before = processor_time().expect("the kernel counts it");
        let end = Instant::now() + Duration::from_millis(500);
        while Instant::now() < end {
            for _ in 0..1000 {
                let _ = std::hint::black_box(std::fs::metadata("/"));
            }
        }
        processor_time()
            .expect("the kernel counts it")
            .saturating_sub(before)
    })
    .join()
    .expect("a worker");
    let process = process_time()
        .expect("the kernel counts it")
        .saturating_sub(process);
    assert!(
        process + Duration::from_millis(40) >= thread,
        "the thread used {thread:?} and the process {process:?}"
    );
}

// --- The wait that counts the work -----------------------------------------------------

/// A clock of the processor that runs `speed` times as fast as the wall clock:
/// a work that uses `speed` processors, or a hundredth of one.
fn processor_at(speed: f64) -> impl FnMut() -> Option<Duration> {
    let started = Instant::now();
    move || Some(started.elapsed().mul_f64(speed))
}

fn panic_message(run: impl FnOnce()) -> String {
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(run))
        .expect_err("the wait was meant to give up");
    caught
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| caught.downcast_ref::<&str>().map(ToString::to_string))
        .expect("a message")
}

#[test]
fn a_wait_for_a_work_that_goes_on_is_not_given_up_while_the_processor_is_used() {
    // The patience is half a second and the work takes a second: a processor
    // that is used a second in every fifty milliseconds shows it every time.
    let ends = Instant::now() + Duration::from_secs(1);
    wait_while_it_works_by(
        "the work",
        Duration::from_millis(500),
        Duration::from_secs(600),
        processor_at(20.0),
        || Instant::now() >= ends,
    );
}

#[test]
fn a_wait_for_a_work_that_stopped_is_given_up_after_the_patience() {
    // A loop that waits uses some of the processor itself (here half a second
    // of it for each second), and that is not a work: it takes a second of
    // processor time to be one.
    let message = panic_message(|| {
        wait_while_it_works_by(
            "the work",
            Duration::from_millis(500),
            Duration::from_secs(3),
            processor_at(0.5),
            || false,
        );
    });
    assert_eq!(message, "gave up waiting for the work: nothing was working");
}

#[test]
fn a_wait_for_a_work_that_does_not_end_is_given_up_after_the_budget() {
    let ends = Instant::now() + Duration::from_secs(3);
    let message = panic_message(|| {
        wait_while_it_works_by(
            "the work",
            Duration::from_secs(20),
            Duration::from_secs(2),
            processor_at(20.0),
            || Instant::now() >= ends,
        );
    });
    assert!(
        message.starts_with("gave up waiting for the work: it used ")
            && message.ends_with(" of the processor"),
        "{message}"
    );
}

#[test]
fn where_the_kernel_does_not_count_the_wait_is_a_wait_of_time() {
    let message = panic_message(|| {
        wait_while_it_works_by(
            "the work",
            Duration::from_millis(300),
            Duration::from_secs(600),
            || None,
            || false,
        );
    });
    assert_eq!(message, "gave up waiting for the work");
    let ends = Instant::now() + Duration::from_millis(100);
    wait_while_it_works_by(
        "the work",
        Duration::from_secs(20),
        Duration::from_secs(600),
        || None,
        || Instant::now() >= ends,
    );
}
