// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What a test needs to put a window on the headless display and wait for it.
//!
//! `make test` runs every test on a Broadway display of its own, with nothing
//! behind it: a window opened here is never seen. The helpers refuse to run on
//! any other display, so a `cargo test` outside `make` cannot open a window on
//! the owner's screen.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use adw::prelude::*;
use relm4::{adw, gtk};

/// The name of the type of GDK's Broadway display.
const BROADWAY_DISPLAY: &str = "GdkBroadwayDisplay";

/// Whether the default display is the headless one that `make test` starts.
pub fn is_headless() -> bool {
    gtk::gdk::Display::default().is_some_and(|display| display.type_().name() == BROADWAY_DISPLAY)
}

/// Stops the test unless the display is the headless one.
pub fn require_headless() {
    assert!(
        is_headless(),
        "this test opens a window: run it with `make test`, which gives it a headless display"
    );
}

/// The font of the design (`design/spec/`), whatever the system has.
const DESIGN_FONT: &str = "Adwaita Sans 11";

thread_local! {
    /// Whether the settings of the tests were given on this thread.
    static SET_UP: Cell<bool> = const { Cell::new(false) };
}

/// Starts the app's `GtkApplication`, as GTK needs it before it makes a
/// window, and returns it. Calling it again is harmless.
pub fn start_application() -> gtk::Application {
    require_headless();
    let app = relm4::main_application();
    // The resources first: the base path is read when the application
    // registers, and a missing icon is drawn as a broken image.
    super::resources::register(&app);
    app.register(gtk::gio::Cancellable::NONE)
        .expect("the test application registers");
    // The settings are given once: a test that turned the animations on for
    // itself (`with_animations`) keeps them until it lets go.
    let first = !SET_UP.replace(true);
    if let Some(settings) = gtk::Settings::default().filter(|_| first) {
        // A blinking cursor redraws the entry every half second, which a
        // test does not need.
        settings.set_gtk_cursor_blink(false);
        // See [`with_animations`].
        settings.set_gtk_enable_animations(false);
        // The font and the buttons of the design: what a picture shows is what
        // the person sees, in the suite and alone.
        settings.set_gtk_font_name(Some(DESIGN_FONT));
        settings.set_gtk_decoration_layout(Some(":close"));
    }
    app
}

/// Turns the animations of the toolkit on, for a test that is about one, until
/// the guard goes out of scope.
///
/// **They are off in every test.** Broadway cannot draw some of the animations
/// that libadwaita plays: replacing a toast that has been on screen for a
/// moment (the toast that leaves and the one that comes are in one frame)
/// makes `gtk4-broadwayd` abort with `append_node_ops: assertion failed:
/// (!reused_node->consumed)`, every time, once a browser acknowledges the
/// frames. With the animations off, a toast, a dialog, a page of the
/// navigation or a sidebar goes to its end at once, and nothing else changes.
///
/// What that stops proving: that a transition looks right, that a test sees a
/// widget half way, and that code survives a second change that arrives while
/// the first still animates. A test that needs the animation turns it on here
/// and must not put a toast, a dialog or a sidebar through it.
pub fn with_animations() -> Animations {
    start_application();
    let settings = gtk::Settings::default();
    if let Some(settings) = &settings {
        settings.set_gtk_enable_animations(true);
    }
    Animations(())
}

/// Turns the animations off again when it is dropped: see [`with_animations`].
#[must_use = "the animations are on only while this is alive"]
pub struct Animations(());

impl Drop for Animations {
    fn drop(&mut self) {
        if let Some(settings) = gtk::Settings::default() {
            settings.set_gtk_enable_animations(false);
        }
    }
}

/// Destroys every window that is open, and lets the display see it.
pub fn close_all_windows() {
    for toplevel in gtk::Window::list_toplevels() {
        if let Some(window) = toplevel.downcast_ref::<gtk::Window>() {
            window.destroy();
        }
    }
    settle();
}

/// Closes every window when it goes out of scope: the first thing a test that
/// opens windows by hand declares (`let _windows = CloseWindows;`), so that the
/// next test of the process finds a bare display. A `ComponentTester` closes
/// its own window by itself.
pub struct CloseWindows;

impl Drop for CloseWindows {
    fn drop(&mut self) {
        close_all_windows();
    }
}

/// Types a key on the headless display, as a keyboard would, and waits until
/// a window has seen it, and a moment more for its answer.
///
/// The key goes through the fake browser that `build-aux/run-headless.sh`
/// connects to the display, so that GTK sees a real key event: it reaches the
/// widget in focus first, then its parents, then the accelerators of the
/// application, in the order GTK decides. A call of `activate()` on an action
/// shows none of that.
///
/// Two things are waited for, because the display answers when it answers and
/// a machine that is busy makes it late:
///
/// - **The keyboard.** The display sends a key to the window that has the
///   focus, and a window gets it a moment after it is on screen (`is_active`).
///   A key typed before that is dropped by the display, and nothing says so:
///   it was the key that went missing, one test in a hundred.
/// - **The key itself.** A controller of the capture phase, on every window
///   and on the widget that has the focus and every one above it (a key goes
///   to a dialog that is open by a path that skips the window), tells when it
///   came.
///
/// A key that never comes stops the test with that message.
pub fn press(key: gtk::gdk::Key, state: gtk::gdk::ModifierType) {
    press_keyval(gtk::glib::translate::IntoGlib::into_glib(key), state);
}

/// Types a character as it is on the keyboard, with Shift when it is a
/// capital letter.
pub fn type_char(character: char) {
    let state = if character.is_uppercase() {
        gtk::gdk::ModifierType::SHIFT_MASK
    } else {
        gtk::gdk::ModifierType::empty()
    };
    press_keyval(gtk::gdk::unicode_to_keyval(u32::from(character)), state);
}

fn press_keyval(keyval: u32, state: gtk::gdk::ModifierType) {
    let path = std::env::var_os("LECTERN_KEYS_FILE")
        .expect("no fake browser: run the test with `make test`");
    press_to(&path, PATIENCE, keyval, state);
}

/// [`press`] to the file `path` that a fake browser reads, waiting at most
/// `patience` for each of the two things it waits for: the proofs of `press`
/// give it a file that nobody reads, and a short patience.
pub(super) fn press_to(
    path: &std::ffi::OsStr,
    patience: Duration,
    keyval: u32,
    state: gtk::gdk::ModifierType,
) {
    let windows: Vec<gtk::Window> = gtk::Window::list_toplevels()
        .into_iter()
        .filter_map(|widget| widget.downcast::<gtk::Window>().ok())
        .collect();
    if windows.is_empty() {
        write_key(path, keyval, state);
        run_for(Duration::from_millis(150));
        return;
    }
    wait_until_for("a window to have the keyboard", patience, || {
        windows.iter().any(GtkWindowExt::is_active)
    });

    let arrived = Rc::new(Cell::new(false));
    let mut watching: Vec<(gtk::Widget, gtk::EventControllerKey)> = Vec::new();
    let mut watch = |widget: gtk::Widget| {
        let controller = gtk::EventControllerKey::new();
        controller.set_propagation_phase(gtk::PropagationPhase::Capture);
        let arrived = Rc::clone(&arrived);
        controller.connect_key_pressed(move |_, _, _, _| {
            arrived.set(true);
            gtk::glib::Propagation::Proceed
        });
        widget.add_controller(controller.clone());
        watching.push((widget, controller));
    };
    for window in &windows {
        watch(window.clone().upcast());
        // The widget in focus and every one above it: a dialog that is open
        // takes the key by its own path, which does not go through the window.
        let mut at = GtkWindowExt::focus(window);
        while let Some(widget) = at {
            at = widget.parent();
            if widget.upcast_ref::<gtk::Widget>() != window.upcast_ref::<gtk::Widget>() {
                watch(widget);
            }
        }
    }

    write_key(path, keyval, state);
    wait_until_for("the key to reach a window", patience, || arrived.get());
    // And a moment for what the key did: a message, a change of focus.
    run_for(Duration::from_millis(100));
    for (widget, controller) in watching {
        widget.remove_controller(&controller);
    }
}

fn write_key(path: &std::ffi::OsStr, keyval: u32, state: gtk::gdk::ModifierType) {
    write_line(path, &format!("{keyval} {}\n", state.bits()));
}

fn write_line(path: &std::ffi::OsStr, text: &str) {
    use std::io::Write;

    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(path)
        .expect("the file of the keys");
    // One write, so that the browser never reads half a line.
    file.write_all(text.as_bytes()).expect("write the key");
}

/// The file of the keys, once a window of the test has the keyboard.
fn keys_for_a_window() -> std::ffi::OsString {
    wait_until("a window to have the keyboard", || {
        gtk::Window::list_toplevels()
            .into_iter()
            .filter_map(|widget| widget.downcast::<gtk::Window>().ok())
            .any(|window| window.is_active())
    });
    std::env::var_os("LECTERN_KEYS_FILE").expect("no fake browser: run the test with `make test`")
}

/// Holds a key down, as a person who leans on it does: the press, the repeats
/// that a keyboard sends every 33 ms, with no release between them, and the
/// release at the end.
pub fn hold(key: gtk::gdk::Key, state: gtk::gdk::ModifierType, repeats: u32) {
    let path = keys_for_a_window();
    let keyval: u32 = gtk::glib::translate::IntoGlib::into_glib(key);
    let line = |kind: &str| format!("{kind} {keyval} {}\n", state.bits());
    write_line(&path, &line("d"));
    run_for(Duration::from_millis(300));
    for _ in 0..repeats {
        write_line(&path, &line("d"));
        run_for(Duration::from_millis(33));
    }
    write_line(&path, &line("u"));
    run_for(Duration::from_millis(200));
}

/// Types keys that reach the window in one go, as when it was busy while the
/// person typed them.
pub fn press_together(keys: &[(gtk::gdk::Key, gtk::gdk::ModifierType)]) {
    let path = keys_for_a_window();
    let lines: Vec<String> = keys
        .iter()
        .map(|(key, state)| {
            let keyval: u32 = gtk::glib::translate::IntoGlib::into_glib(*key);
            format!("{keyval} {}\n", state.bits())
        })
        .collect();
    write_line(&path, &lines.concat());
    // The window is busy, and does not hear the keys one by one.
    std::thread::sleep(Duration::from_millis(100));
    run_for(Duration::from_millis(200));
}

/// Runs the main loop until nothing is waiting: the messages of the
/// components, the changes of the widgets.
///
/// It does not wait for a frame, and on Broadway frames are slow (see
/// [`wait_for_frames`]): a layout, a size, a style or an animation needs
/// [`wait_until`] or [`wait_for_frames`], not this.
///
/// It needs 30 ms with nothing to run, which never come while a spinner turns
/// or a timer shorter than that is on: the test fails and says so, after the
/// patience of a wait. There, [`wait_until`] or [`run_for`].
pub fn settle() {
    settle_for(PATIENCE);
}

/// [`settle`], with the patience that the caller chooses.
pub(super) fn settle_for(patience: Duration) {
    assert!(
        settle_at_most(patience),
        "the main loop is never quiet: is there a spinner, or a timer that runs all the time?"
    );
}

/// [`settle`] for where a spinner may be on screen: runs the main loop until
/// nothing is waiting or `limit` has passed, and says whether it went quiet.
pub fn settle_at_most(limit: Duration) -> bool {
    let context = gtk::glib::MainContext::default();
    let end = Instant::now() + limit;
    let mut quiet_since = Instant::now();
    while quiet_since.elapsed() < Duration::from_millis(30) {
        if Instant::now() >= end {
            return false;
        }
        if context.iteration(false) {
            quiet_since = Instant::now();
        } else {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    true
}

/// Runs the main loop for `duration`: for an animation, which needs time and
/// not only events.
pub fn run_for(duration: Duration) {
    let context = gtk::glib::MainContext::default();
    let end = Instant::now() + duration;
    while Instant::now() < end {
        if !context.iteration(false) {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

/// How long a wait lasts before the test fails: generous, since the machine
/// is shared and a frame takes a second.
const PATIENCE: Duration = Duration::from_secs(20);

/// Runs the main loop until `condition` holds, and fails the test, saying
/// `what` it was waiting for, if it does not within twenty seconds.
pub fn wait_until(what: &str, condition: impl FnMut() -> bool) {
    wait_until_for(what, PATIENCE, condition);
}

/// The same, with the patience that the caller chooses.
fn wait_until_for(what: &str, patience: Duration, mut condition: impl FnMut() -> bool) {
    let context = gtk::glib::MainContext::default();
    let end = Instant::now() + patience;
    while !condition() {
        assert!(Instant::now() < end, "gave up waiting for {what}");
        if !context.iteration(false) {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

/// Waits until `widget`'s frame clock has run `frames` frames, so that what
/// was changed before the call has been laid out, styled and painted.
///
/// **A trap of the headless display, closed by `build-aux/run-headless.sh`.**
/// Broadway paces its frames by what a browser acknowledges. With none behind
/// it the frame clock falls back to one frame a second (measured on GTK 4.24:
/// ticks at 0.77, 1.77 and 2.77 s), and everything that needs a frame (a size,
/// a breakpoint, a style, the first mapping of a window, the steps of an
/// animation) takes that long: the suite ran in 106 s. The runner starts a fake
/// browser (`build-aux/broadway-client.py`) that acknowledges the frames, and
/// the clock runs at the display's own rate: 4.5 s for the same suite. A test
/// run by hand on a bare Broadway is slow again, but right. A tick comes at the
/// start of its frame, and layout and paint follow it in the same turn of the
/// loop: after one tick, a change made before the call is laid out.
pub fn wait_for_frames(widget: &impl IsA<gtk::Widget>, frames: u32) {
    let ticks = Rc::new(Cell::new(0_u32));
    let counter = Rc::clone(&ticks);
    let id = widget.add_tick_callback(move |_, _| {
        counter.set(counter.get() + 1);
        gtk::glib::ControlFlow::Continue
    });
    wait_until("the frames", || ticks.get() >= frames);
    id.remove();
    // What was queued by the frames (an idle that gives a cursor back, a
    // focus that moves) is the lowest priority of the loop: on a machine that
    // is busy it can still be waiting when the frame is done. A test that
    // looks at the result must not see the moment before it.
    drain_queued();
}

/// Runs everything that is ready in the main loop right now, at any priority,
/// until nothing is.
fn drain_queued() {
    let context = gtk::glib::MainContext::default();
    for _ in 0..10_000 {
        if !context.iteration(false) {
            return;
        }
    }
}

/// The size of the headless display: a window cannot be given more than this
/// by its default size.
fn display_size() -> (i32, i32) {
    let geometry = gtk::gdk::Display::default()
        .and_then(|display| display.monitors().item(0))
        .and_downcast::<gtk::gdk::Monitor>()
        .map(|monitor| monitor.geometry());
    geometry.map_or((1024, 768), |area| (area.width(), area.height()))
}

/// A window and the minimum size it had before `resize` touched it.
type Minimum = (gtk::glib::WeakRef<gtk::Window>, (i32, i32));

thread_local! {
    /// The minimum size that windows had before `resize` made them larger
    /// than the display, to give back when they shrink.
    static MINIMUMS: RefCell<Vec<Minimum>> = const { RefCell::new(Vec::new()) };
}

/// The minimum size a window had before `resize` touched it.
fn remembered_minimum(window: &gtk::Window) -> (i32, i32) {
    MINIMUMS.with_borrow_mut(|known| {
        known.retain(|(weak, _)| weak.upgrade().is_some());
        if let Some((_, minimum)) = known
            .iter()
            .find(|(weak, _)| weak.upgrade().as_ref() == Some(window))
        {
            return *minimum;
        }
        let minimum = window.size_request();
        known.push((window.downgrade(), minimum));
        minimum
    })
}

/// Gives a window that is on screen a new size, as a user dragging its edge
/// would, and waits until it has it: breakpoints and layouts follow.
///
/// Two traps of the headless display, both met here:
///
/// - the size comes with the next frame, up to a second later, and
///   `set_default_size` returns at once;
/// - a default size larger than the display (1024 x 768 under Broadway) is
///   cut to it, so a larger size goes in as the minimum size of the window
///   itself, the one request that the display cannot refuse (on the content
///   of an `AdwApplicationWindow` it is refused, with a warning); a smaller
///   size gives the window's own minimum back.
pub fn resize(window: &impl IsA<gtk::Window>, width: i32, height: i32) {
    let window: &gtk::Window = window.upcast_ref();
    let (display_width, display_height) = display_size();
    let (minimum_width, minimum_height) = remembered_minimum(window);
    window.set_size_request(
        if width > display_width {
            width
        } else {
            minimum_width
        },
        if height > display_height {
            height
        } else {
            minimum_height
        },
    );
    window.set_default_size(width, height);
    wait_until("the window to take its new size", || {
        window.width() == width && window.height() == height
    });
    // The breakpoints and the layouts follow the size in the next frame.
    wait_for_frames(window, 1);
}

/// Draws what is in `window`, or stops drawing it, for the tests that are about
/// sizes, pages, keys and the focus, and that the display does not survive.
///
/// When the pane of the sections is hidden and shown, or hidden in the wide
/// window and then collapsed by a narrower one, `gtk4-broadwayd` aborts with
/// `decode_nodes: assertion failed: (node != NULL)`, in one test or another and
/// not in every run: the frame names a node that the display has forgotten. GTK
/// makes no node of a widget that is fully transparent; its size, the
/// breakpoints, what is mapped and the focus are the real ones.
pub fn draw_content(window: &adw::ApplicationWindow, drawn: bool) {
    if let Some(content) = window.content() {
        content.set_opacity(if drawn { 1.0 } else { 0.0 });
    }
}

/// The style the pictures and the dark tests ask for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    Light,
    Dark,
}

impl Look {
    /// The name that the pictures carry: `light` or `dark`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    /// Makes the whole app use this style, whatever the system says.
    pub fn apply(self) {
        let scheme = match self {
            Self::Light => adw::ColorScheme::ForceLight,
            Self::Dark => adw::ColorScheme::ForceDark,
        };
        adw::StyleManager::default().set_color_scheme(scheme);
        // A spinner may be on screen, in a picture of it.
        settle_at_most(Duration::from_millis(250));
    }
}
