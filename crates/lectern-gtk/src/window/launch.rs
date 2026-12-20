// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The start and the end of the app around the window: the settings, the
//! network, and the window that says why the app could not start. `main.rs`
//! puts them in order.

use std::time::Duration;

use gettextrs::gettext;
use lectern_core::facade::state::Network;
use lectern_core::facade::AppCore;
use relm4::gtk::{self, gio, glib};
use relm4::{adw, main_application, ComponentParts, ComponentSender, SimpleComponent};

use adw::prelude::*;

use super::style::Style;

/// The settings of the app, or `None` when their schema is not installed:
/// opening them then aborts the process, as a build that is run from the source
/// folder would see.
pub fn settings(app_id: &str) -> Option<gio::Settings> {
    settings_in(gio::SettingsSchemaSource::default().as_ref(), app_id)
}

/// The settings of `app_id`, if `schemas` has their schema.
fn settings_in(schemas: Option<&gio::SettingsSchemaSource>, app_id: &str) -> Option<gio::Settings> {
    let installed = schemas
        .and_then(|source| source.lookup(app_id, true))
        .is_some();
    if !installed {
        tracing::warn!("the settings schema is not installed; the window keeps nothing");
    }
    installed.then(|| gio::Settings::new(app_id))
}

/// How long a Lectern that finds the library held waits to know what the holder
/// is doing, and how often it looks. The longest the holder takes is to close
/// (`CLOSE_LIMIT` of the backend, 12 seconds) or to open its library, and a
/// holder that takes more than this has hung: the newcomer does not open a
/// second core, and says so to the person.
const WAIT_LIMIT: Duration = Duration::from_secs(30);
const WAIT_POLL: Duration = Duration::from_millis(50);

/// How long a Lectern that asked the running one for its window looks at
/// whether it is still there. One that was closing lets the application's name
/// go a few milliseconds after it stops answering.
const ASKED_LIMIT: Duration = Duration::from_millis(250);
const ASKED_POLL: Duration = Duration::from_millis(10);

/// The name that the one Lectern with the library open owns on the session bus,
/// from before the core opens until the core is closed, which is longer than
/// the application's own name: that one goes with the window, at the end of
/// `run`, and the core closes after it.
fn library_name(app_id: &str) -> String {
    format!("{app_id}.Library")
}

/// What the start found out about the other Lecterns.
#[derive(Debug)]
pub enum Claim {
    /// The library is this one's: it opens the core, and holds the claim until
    /// the core is closed.
    Mine(Library),
    /// Another Lectern is running, or is about to, and shows the window: this
    /// one asks it to ([`ask_the_other`]), and leaves (the core opens once).
    Other,
    /// Another Lectern holds the library, shows no window and does not let go.
    Hung,
}

/// The claim on the library. It is let go by [`Library::release`], when the
/// core is closed, and by the end of the process at the latest. With no session
/// bus there is nothing to hold, and the app starts as it would alone.
#[derive(Debug)]
pub struct Library {
    held: Option<(gio::DBusConnection, String)>,
}

impl Library {
    fn nothing_to_hold() -> Self {
        Self { held: None }
    }

    /// Whether a name is held on the bus.
    pub fn is_held(&self) -> bool {
        self.held.is_some()
    }

    /// Lets the library go: the next Lectern that waits for it may start.
    pub fn release(mut self) {
        self.let_go();
    }

    fn let_go(&mut self) {
        if let Some((bus, name)) = self.held.take() {
            if let Err(error) = call(&bus, "ReleaseName", &(name.as_str(),).to_variant()) {
                tracing::warn!(%error, "could not let go of the library's name");
            }
        }
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        self.let_go();
    }
}

/// Takes the library, or says whose it is, before the core opens. See
/// [`claim_on`].
pub fn claim_library(app_id: &str) -> Claim {
    let Ok(bus) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else {
        return Claim::Mine(Library::nothing_to_hold());
    };
    claim_on(&bus, app_id, WAIT_LIMIT, WAIT_POLL)
}

/// The three cases of a library that somebody else holds, which decide on what
/// the holder does with the application's name:
///
/// - it owns the name: it is running, and shows the window, so this one leaves;
/// - it does not own it yet: it is starting, and will own it in a moment, or
///   it failed, and lets the library go;
/// - it does not own it any more: it is closing, its window is gone and its
///   library is still open, and the library is let go in a moment.
///
/// In the last two this one waits, and looks again, until one of the other
/// cases is the answer, or until `limit`, when the holder has hung. So two
/// launches in a row never open two cores, and a launch while the first closes
/// always ends with a window. A bus that answers with an error is no bus.
fn claim_on(bus: &gio::DBusConnection, app_id: &str, limit: Duration, poll: Duration) -> Claim {
    let name = library_name(app_id);
    let started = std::time::Instant::now();
    loop {
        match request(bus, &name) {
            Ok(true) => {
                return Claim::Mine(Library {
                    held: Some((bus.clone(), name)),
                });
            }
            Ok(false) => {}
            Err(error) => {
                tracing::warn!(%error, "could not claim the library on the bus; starting alone");
                return Claim::Mine(Library::nothing_to_hold());
            }
        }
        if has_owner(bus, app_id) {
            return Claim::Other;
        }
        if started.elapsed() >= limit {
            tracing::warn!("the library is held by a Lectern that does not let go");
            return Claim::Hung;
        }
        std::thread::sleep(poll);
    }
}

/// Asks the Lectern that is running to show its window, and says whether it was
/// there to do it. One that was closing when it was asked still owned the
/// application's name and did not answer any more: the launch would end with no
/// window at all, so the caller claims the library again.
///
/// It asks with an application of its own, and not with `main_application`,
/// which can be registered only once and may still have to run.
pub fn ask_the_other(app_id: &str, flags: gio::ApplicationFlags) -> bool {
    let _ = gtk::Application::new(Some(app_id), flags).run();
    let Ok(bus) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else {
        return true;
    };
    stays(&bus, app_id, ASKED_LIMIT, ASKED_POLL)
}

/// Whether `name` has an owner all along `limit`.
fn stays(bus: &gio::DBusConnection, name: &str, limit: Duration, poll: Duration) -> bool {
    let started = std::time::Instant::now();
    while has_owner(bus, name) {
        if started.elapsed() >= limit {
            return true;
        }
        std::thread::sleep(poll);
    }
    false
}

/// A call to the bus itself.
fn call(
    bus: &gio::DBusConnection,
    method: &str,
    parameters: &glib::Variant,
) -> Result<glib::Variant, glib::Error> {
    bus.call_sync(
        Some("org.freedesktop.DBus"),
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
        method,
        Some(parameters),
        None,
        gio::DBusCallFlags::NONE,
        1000,
        gio::Cancellable::NONE,
    )
}

/// Asks for `name`, without a place in the queue: whether it is this one's.
fn request(bus: &gio::DBusConnection, name: &str) -> Result<bool, glib::Error> {
    // DBUS_NAME_FLAG_DO_NOT_QUEUE.
    const DO_NOT_QUEUE: u32 = 4;
    const PRIMARY_OWNER: u32 = 1;
    const ALREADY_OWNER: u32 = 4;
    let reply = call(bus, "RequestName", &(name, DO_NOT_QUEUE).to_variant())?;
    let code = reply.child_value(0).get::<u32>().unwrap_or(0);
    Ok(matches!(code, PRIMARY_OWNER | ALREADY_OWNER))
}

/// Whether somebody owns `name`. No answer is nobody.
fn has_owner(bus: &gio::DBusConnection, name: &str) -> bool {
    call(bus, "NameHasOwner", &(name,).to_variant())
        .ok()
        .and_then(|reply| reply.child_value(0).get::<bool>())
        .unwrap_or(false)
}

/// What the network is, from what the system says.
pub fn network_of(available: bool) -> Network {
    if available {
        Network::Online
    } else {
        Network::Offline
    }
}

/// Tells `core` whenever `monitor` says that the network came or went. Sync
/// Now is off while offline, and the cycle waits for the network.
pub fn watch_network(core: &AppCore, monitor: &gio::NetworkMonitor) -> glib::SignalHandlerId {
    let core = core.clone();
    monitor.connect_network_changed(move |_, available| core.set_network(network_of(available)))
}

/// What it takes to say that the app could not start.
#[derive(Debug)]
pub struct FailureInit {
    /// The sentence for the person, from `words::sentence`.
    pub message: String,
    /// Where the style is kept: the window that says it follows it too.
    pub settings: Option<gio::Settings>,
}

/// The window of an app that could not start: what happened, in a sentence, and
/// a way out. It is the only window then, and the app ends with it.
pub struct Failure;

#[relm4::component(pub)]
impl SimpleComponent for Failure {
    type Init = FailureInit;
    type Input = ();
    type Output = ();

    view! {
        adw::ApplicationWindow {
            set_title: Some(&gettext("Lectern")),
            set_default_size: (480, 420),

            #[wrap(Some)]
            set_content = &adw::ToolbarView {
                add_top_bar = &adw::HeaderBar {},

                #[wrap(Some)]
                set_content = &adw::StatusPage {
                    set_icon_name: Some("dialog-warning-symbolic"),
                    set_title: &gettext("Lectern Could Not Start"),
                    set_description: Some(&init.message),

                    #[wrap(Some)]
                    set_child = &gtk::Button {
                        set_label: &gettext("Quit"),
                        set_halign: gtk::Align::Center,
                        add_css_class: "pill",
                        add_css_class: "suggested-action",
                        connect_clicked => |_| main_application().quit(),
                    },
                },
            },
        }
    }

    fn init(
        init: Self::Init,
        root: Self::Root,
        _sender: ComponentSender<Self>,
    ) -> ComponentParts<Self> {
        Style::load(init.settings.as_ref()).apply();
        let widgets = view_output!();
        ComponentParts {
            model: Self,
            widgets,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::core::backend::Backend;
    use crate::window::restore::tests::settings_in_memory;
    use lectern_core::facade::paths::Paths;
    use lectern_core::facade::FacadeError;

    #[test]
    fn the_network_is_what_the_system_says() {
        assert_eq!(network_of(true), Network::Online);
        assert_eq!(network_of(false), Network::Offline);
    }

    /// A session bus of its own, for the tests of the claim: the tests never
    /// reach the bus of the person.
    struct PrivateBus {
        daemon: std::process::Child,
        address: String,
        folder: std::path::PathBuf,
    }

    impl PrivateBus {
        fn start() -> Self {
            use std::io::BufRead;
            let folder = std::env::temp_dir().join(format!(
                "lectern-bus-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |since| since.as_nanos())
            ));
            std::fs::create_dir_all(&folder).expect("a temporary folder");
            let mut daemon = std::process::Command::new("dbus-daemon")
                .args(["--session", "--nofork", "--print-address=1"])
                .arg(format!("--address=unix:path={}/bus", folder.display()))
                .stdout(std::process::Stdio::piped())
                .spawn()
                .expect("the sandbox has a dbus-daemon");
            let mut address = String::new();
            std::io::BufReader::new(daemon.stdout.take().expect("its address"))
                .read_line(&mut address)
                .expect("the address of the bus");
            Self {
                daemon,
                address: address.trim().to_owned(),
                folder,
            }
        }

        /// Another process on the bus: a connection of its own.
        fn connect(&self) -> gio::DBusConnection {
            gio::DBusConnection::for_address_sync(
                &self.address,
                gio::DBusConnectionFlags::AUTHENTICATION_CLIENT
                    | gio::DBusConnectionFlags::MESSAGE_BUS_CONNECTION,
                None,
                gio::Cancellable::NONE,
            )
            .expect("a connection to the private bus")
        }
    }

    impl Drop for PrivateBus {
        fn drop(&mut self) {
            let _ = self.daemon.kill();
            let _ = self.daemon.wait();
            let _ = std::fs::remove_dir_all(&self.folder);
        }
    }

    const APP: &str = "io.example.Lectern";
    const QUICK: Duration = Duration::from_millis(10);

    fn take(bus: &gio::DBusConnection, name: &str) {
        assert!(request(bus, name).expect("the bus answers"), "{name}");
    }

    fn claim_in(bus: &gio::DBusConnection, limit: Duration) -> Claim {
        claim_on(bus, APP, limit, QUICK)
    }

    /// Runs `then` on a connection of its own after `delay`: another Lectern
    /// that does something in the meantime.
    fn later(
        bus: &PrivateBus,
        delay: Duration,
        then: impl FnOnce(&gio::DBusConnection) + Send + 'static,
    ) -> std::thread::JoinHandle<()> {
        let address = bus.address.clone();
        std::thread::spawn(move || {
            std::thread::sleep(delay);
            let other = gio::DBusConnection::for_address_sync(
                &address,
                gio::DBusConnectionFlags::AUTHENTICATION_CLIENT
                    | gio::DBusConnectionFlags::MESSAGE_BUS_CONNECTION,
                None,
                gio::Cancellable::NONE,
            )
            .expect("a connection to the private bus");
            then(&other);
        })
    }

    #[test]
    fn a_library_that_is_free_is_taken_and_held_until_it_is_let_go() {
        let bus = PrivateBus::start();
        let mine = bus.connect();
        let name = library_name(APP);

        let Claim::Mine(library) = claim_in(&mine, Duration::from_secs(5)) else {
            panic!("a library that nobody holds is this one's");
        };
        assert!(library.is_held());
        let other = bus.connect();
        assert!(!request(&other, &name).unwrap(), "held by the first");

        library.release();
        assert!(request(&other, &name).unwrap(), "let go");
    }

    #[test]
    fn a_library_that_a_running_lectern_holds_is_left_to_it_at_once() {
        let bus = PrivateBus::start();
        let running = bus.connect();
        take(&running, &library_name(APP));
        take(&running, APP);

        let started = std::time::Instant::now();
        assert!(matches!(
            claim_in(&bus.connect(), Duration::from_secs(20)),
            Claim::Other
        ));
        assert!(started.elapsed() < Duration::from_secs(2), "at once");
    }

    #[test]
    fn a_library_that_a_starting_lectern_holds_is_waited_for_until_it_owns_the_application() {
        let bus = PrivateBus::start();
        let starting = bus.connect();
        take(&starting, &library_name(APP));

        // It owns the application's name 300 ms later, and keeps it: the window
        // is up.
        let owner = later(&bus, Duration::from_millis(300), {
            let starting = starting.clone();
            move |_| take(&starting, APP)
        });
        let started = std::time::Instant::now();
        let claim = claim_in(&bus.connect(), Duration::from_secs(20));
        owner.join().expect("the other Lectern");

        assert!(matches!(claim, Claim::Other), "{claim:?}");
        assert!(
            started.elapsed() >= Duration::from_millis(250),
            "it waited: {:?}",
            started.elapsed()
        );
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "for the name, and not for the limit"
        );
    }

    #[test]
    fn a_library_that_a_closing_lectern_holds_is_waited_for_until_it_is_let_go_and_then_taken() {
        let bus = PrivateBus::start();
        // Its window is gone (the application's name too), and its core is
        // still closing.
        let closing = bus.connect();
        take(&closing, &library_name(APP));
        let name = library_name(APP);
        let letting_go = later(&bus, Duration::from_millis(300), move |_| {
            call(&closing, "ReleaseName", &(name.as_str(),).to_variant()).expect("let go");
            // Kept until here: the connection of the closing Lectern.
            drop(closing);
        });
        let started = std::time::Instant::now();
        let claim = claim_in(&bus.connect(), Duration::from_secs(20));
        letting_go.join().expect("the other Lectern");

        assert!(matches!(claim, Claim::Mine(_)), "{claim:?}");
        assert!(
            started.elapsed() >= Duration::from_millis(250),
            "it waited: {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn a_library_that_is_held_for_ever_does_not_open_a_second_core() {
        let bus = PrivateBus::start();
        let hung = bus.connect();
        take(&hung, &library_name(APP));

        let started = std::time::Instant::now();
        let claim = claim_in(&bus.connect(), Duration::from_millis(300));

        assert!(matches!(claim, Claim::Hung), "{claim:?}");
        assert!(started.elapsed() >= Duration::from_millis(300));
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn a_lectern_that_was_asked_and_stays_has_the_window() {
        let bus = PrivateBus::start();
        let running = bus.connect();
        take(&running, APP);

        assert!(stays(
            &bus.connect(),
            APP,
            Duration::from_millis(200),
            QUICK
        ));
    }

    #[test]
    fn a_lectern_that_was_closing_when_it_was_asked_does_not_count_as_there() {
        let bus = PrivateBus::start();
        let closing = bus.connect();
        take(&closing, APP);
        let ends = later(&bus, Duration::from_millis(50), move |_| {
            closing.close_sync(gio::Cancellable::NONE).expect("closed");
        });

        // The limit is long: it is the name let go that answers, not the time.
        assert!(!stays(&bus.connect(), APP, Duration::from_secs(20), QUICK));
        ends.join().expect("the other Lectern");
        assert!(
            !stays(&bus.connect(), APP, Duration::from_secs(20), QUICK),
            "nobody"
        );
    }

    #[test]
    fn a_holder_that_dies_lets_the_library_go() {
        let bus = PrivateBus::start();
        let dying = bus.connect();
        take(&dying, &library_name(APP));
        let ends = later(&bus, Duration::from_millis(200), move |_| {
            dying.close_sync(gio::Cancellable::NONE).expect("closed");
        });

        let claim = claim_in(&bus.connect(), Duration::from_secs(20));
        ends.join().expect("the other Lectern");

        assert!(matches!(claim, Claim::Mine(_)), "{claim:?}");
    }

    #[test]
    fn the_library_has_a_name_under_the_application_s() {
        assert_eq!(
            library_name("io.github.paivaricardo.Lectern"),
            "io.github.paivaricardo.Lectern.Library"
        );
    }

    #[test]
    fn a_connection_that_holds_the_library_is_still_the_holder_when_it_asks_again() {
        let bus = PrivateBus::start();
        let mine = bus.connect();
        take(&mine, &library_name(APP));

        assert!(matches!(
            claim_in(&mine, Duration::from_secs(5)),
            Claim::Mine(_)
        ));
    }

    #[test]
    fn a_library_that_is_dropped_is_let_go_as_one_that_is_released() {
        let bus = PrivateBus::start();
        // The connection stays: it is the drop that lets go, not its end.
        let mine = bus.connect();
        let Claim::Mine(library) = claim_in(&mine, Duration::from_secs(5)) else {
            panic!("a library that nobody holds is this one's");
        };
        drop(library);

        assert!(request(&bus.connect(), &library_name(APP)).unwrap());
        drop(mine);
    }

    #[test]
    fn a_bus_that_answers_with_an_error_is_no_bus_and_the_app_starts_alone() {
        let bus = PrivateBus::start();
        let gone = bus.connect();
        gone.close_sync(gio::Cancellable::NONE).expect("closed");

        let started = std::time::Instant::now();
        let Claim::Mine(library) = claim_in(&gone, Duration::from_secs(20)) else {
            panic!("an error of the bus is not a library that is held");
        };

        assert!(!library.is_held());
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "it did not wait"
        );
    }

    #[test]
    fn a_lectern_that_leaves_does_not_wait_in_line_for_the_library() {
        let bus = PrivateBus::start();
        let running = bus.connect();
        take(&running, &library_name(APP));
        take(&running, APP);
        let leaving = bus.connect();

        assert!(matches!(
            claim_in(&leaving, Duration::from_secs(5)),
            Claim::Other
        ));
        // The one that runs lets go: the one that left does not get the name
        // behind its back, though its connection is still there.
        call(
            &running,
            "ReleaseName",
            &(library_name(APP).as_str(),).to_variant(),
        )
        .expect("let go");
        assert!(request(&bus.connect(), &library_name(APP)).unwrap());
        drop(leaving);
    }

    #[test]
    fn with_no_bus_the_library_is_this_ones_and_nothing_is_held() {
        // The tests have no session bus.
        let Claim::Mine(library) = claim_library("io.example.NoBus") else {
            panic!("with nobody to ask, the app starts as it would alone");
        };
        assert!(!library.is_held());
    }

    #[test]
    fn no_schema_is_no_settings() {
        assert!(settings_in(None, "io.example.Nothing").is_none());
    }

    #[test]
    fn a_core_that_is_opened_is_closed_in_time_and_answers_closed_after() {
        let folder = std::env::temp_dir().join(format!("lectern-launch-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a temporary folder");
        let backend = Backend::start(Paths::in_folders(&folder, &folder), Network::Offline)
            .expect("the core opens");
        let core = backend.core();

        assert!(backend.close());

        let runtime = relm4::tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("a runtime");
        assert_eq!(runtime.block_on(core.folders()), Err(FacadeError::Closed));
        std::fs::remove_dir_all(&folder).expect("remove the folder");
    }

    #[test]
    fn the_network_that_comes_and_goes_reaches_the_core() {
        let folder = std::env::temp_dir().join(format!("lectern-net-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a temporary folder");
        let backend = Backend::start(Paths::in_folders(&folder, &folder), Network::Offline)
            .expect("the core opens");
        let core = backend.core();
        let monitor = gio::NetworkMonitor::default();

        let handler = watch_network(&core, &monitor);
        monitor.emit_by_name::<()>("network-changed", &[&true]);
        assert_eq!(core.status().network, Network::Online);
        monitor.emit_by_name::<()>("network-changed", &[&false]);
        assert_eq!(core.status().network, Network::Offline);

        monitor.disconnect(handler);
        monitor.emit_by_name::<()>("network-changed", &[&true]);
        assert_eq!(
            core.status().network,
            Network::Offline,
            "a handler that was disconnected does not act"
        );
        assert!(backend.close());
        std::fs::remove_dir_all(&folder).expect("remove the folder");
    }

    /// Calls `then` with the window of the application once it is on screen,
    /// from the loop that `run` starts. A window that never opens ends the
    /// test.
    fn when_the_window_is_open(then: impl Fn(&gtk::Window) + 'static) {
        let mut ticks = 0;
        glib::timeout_add_local(Duration::from_millis(50), move || {
            ticks += 1;
            match main_application().active_window() {
                Some(window) if window.is_mapped() => {
                    then(&window);
                    glib::ControlFlow::Break
                }
                _ if ticks > 400 => panic!("the window did not open in 20 seconds"),
                _ => glib::ControlFlow::Continue,
            }
        });
    }

    /// Fails the test if the application runs for `seconds` more: a test that
    /// waits for its end would hang for ever instead.
    fn the_app_must_end_within(seconds: u32) {
        let timer = glib::timeout_add_seconds_local_once(seconds, move || {
            panic!("the application did not end in {seconds} seconds");
        });
        // The timer goes with the application.
        let timer = std::cell::Cell::new(Some(timer));
        main_application().connect_shutdown(move |_| {
            if let Some(timer) = timer.take() {
                timer.remove();
            }
        });
    }

    /// What `run` of `main.rs` does, on the headless display: the core opens
    /// on a folder, the window runs, and when the application ends the window
    /// has saved where it was and the core closes.
    #[gtk::test]
    fn the_app_runs_the_window_and_its_end_saves_where_it_was_and_closes_the_core() {
        crate::testing::display::require_headless();
        let app = main_application();
        crate::testing::resources::register(&app);
        let folder = std::env::temp_dir().join(format!("lectern-run-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a temporary folder");
        let backend = Backend::start(Paths::in_folders(&folder, &folder), Network::Online)
            .expect("the core opens");
        let core = backend.core();
        let settings = settings_in_memory();
        settings.set_string("style", "dark").expect("a style");

        // The window is open, and the person did nothing: the application
        // ends, as when the session does.
        when_the_window_is_open(|_| main_application().quit());
        the_app_must_end_within(30);
        relm4::RelmApp::from_app(app.clone())
            .with_args(vec!["lectern".to_owned()])
            .run::<crate::window::Window>(crate::window::Init {
                area: crate::contract::Area::Books,
                view: crate::contract::View::Folder(crate::contract::FolderId(4)),
                core,
                settings: Some(settings.clone()),
            });

        let kept = crate::window::restore::Restore::load(&settings);
        assert_eq!(kept.area, crate::contract::Area::Books);
        assert_eq!(
            kept.view,
            crate::contract::View::Folder(crate::contract::FolderId(4))
        );
        assert!(kept.width > 0 && kept.height > 0, "{kept:?}");
        assert_eq!(settings.string("style"), "dark");
        assert!(backend.close());
        std::fs::remove_dir_all(&folder).expect("remove the folder");
    }

    /// The same, for the app that could not start: its window says so, the
    /// button ends the app, and `run` returns.
    #[gtk::test]
    fn the_app_that_could_not_start_ends_with_the_button_of_its_window() {
        crate::testing::display::require_headless();
        let app = main_application();
        crate::testing::resources::register(&app);

        when_the_window_is_open(|window| {
            let button = crate::testing::widget_inspection::find_all_descendants_by_type::<
                gtk::Button,
            >(window)
            .into_iter()
            .find(|button| button.label().as_deref() == Some("Quit"))
            .expect("the Quit button");
            button.emit_clicked();
        });
        the_app_must_end_within(30);
        relm4::RelmApp::from_app(app)
            .with_args(vec!["lectern".to_owned()])
            .run::<Failure>(FailureInit {
                message: "Lectern could not use its folders. Check the disk and the permissions."
                    .to_owned(),
                settings: None,
            });
    }

    #[gtk::test]
    fn the_window_that_says_the_app_could_not_start_says_why_and_follows_the_style() {
        crate::testing::display::start_application();
        let settings = settings_in_memory();
        settings.set_string("style", "dark").expect("a style");
        let tester = crate::testing::ComponentTester::<Failure>::launch(FailureInit {
            message: "Lectern could not read or write your library.".to_owned(),
            settings: Some(settings),
        });

        let page: adw::StatusPage = tester
            .find_widget_by_type::<adw::StatusPage>()
            .expect("the status page");
        assert_eq!(page.title(), "Lectern Could Not Start");
        assert_eq!(
            page.description().as_deref(),
            Some("Lectern could not read or write your library.")
        );
        assert_eq!(Style::current(), Style::Dark);
        Style::System.apply();
    }
}
