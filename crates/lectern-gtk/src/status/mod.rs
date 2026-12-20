// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The status of the sync, at the bottom of the sections pane (TAR-074):
//! two lines and, in the states that have one, a button (`shell.md`, "The area
//! status").
//!
//! It listens to the core by itself. A screen that opens late reads
//! `core.status()` and does not wait for an event; after that
//! `Event::Status` says when it changes. `Status::standing()` says which of
//! the eight rows to draw, and [`words`] says what each row reads.
//!
//! **Calm.** The core says what is true as it changes, and a cycle changes it
//! many times a second. What the widgets draw goes through a
//! [`Damper`](damper::Damper): a sync that begins and ends in an instant never
//! draws its spinner, and a spinner that came up stays long enough to be seen.
//! A screen reader is told of one thing only, the token that stopped working
//! (see [`announcement`]); the rest it reads when the person goes there.
//!
//! **Time.** "2 minutes ago" is true for a minute, with no event to say so.
//! One timer is armed for the moment the words change (and for the damper's
//! next change, when one is pending), only while the bar is on screen, and the
//! bar is read again when it comes back on screen.
//!
//! **Sync Now** (Ctrl+R) is this screen's command. Where it cannot be done
//! (offline, no account, the switch off, a refused token) the action of the
//! window is disabled, which also silences its key and the item of Main
//! Menu: the status is the one that knows, so the status says it.

pub mod announce;
pub mod asked;
pub mod damper;
pub mod offline;
pub mod wake;
pub mod words;

use std::time::Duration;

use gettextrs::gettext;
use jiff::Timestamp;
use lectern_core::facade::events::SyncEvent;
use lectern_core::facade::state::{Activity, Network, Standing, Status as CoreStatus};
use lectern_core::facade::Event;
use relm4::{adw, gtk, ComponentParts, ComponentSender, SimpleComponent};

use gtk::prelude::*;

use crate::actions::catalog::{self, Id};
use crate::contract::{Notice, Services};
use crate::core::{listen, words as core_words};
use asked::Asked;
use damper::{Damper, Smooth, Wait};
use wake::{clock, wall, Wake};

/// A cycle must have lasted this long before the spinner is drawn.
pub const SPINNER_AFTER: Duration = Duration::from_millis(300);
/// A spinner that was drawn stays at least this long.
pub const SPINNER_STAYS: Duration = Duration::from_millis(600);
/// What a click on Sync Now shows without waiting.
const RUSH: Duration = Duration::from_secs(2);

/// The two lines and the button.
pub struct Status {
    services: Services,
    root: gtk::Box,
    /// What the core said last, whole.
    core: CoreStatus,
    /// What the core said, and what the widgets draw of it.
    damper: Damper<Standing>,
    /// What the widgets read now.
    face: Face,
    /// The one timer.
    wake: Wake,
    /// Whether the bar is on screen: the clock only runs then.
    mapped: bool,
    /// Which cycle the person asked for, so that its problem is told.
    asked: Asked,
    /// The window the bar is in, and what it listens to there: the time is
    /// read again when the window becomes the one in use.
    window: Option<(gtk::Window, gtk::glib::SignalHandlerId)>,
}

/// What the widgets show.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Face {
    lines: words::Lines,
    control: Control,
    /// Whether the Sync Now button can be pressed.
    sync_sensitive: bool,
}

/// The one control of the bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Control {
    Nothing,
    SyncNow,
    /// A cycle runs: a spinner takes the place of the icon of the button, which
    /// stays where it is, with the focus if it had it.
    Spinner,
    /// The token stopped working: Connect Instapaper Again.
    ConnectAgain,
}

/// What it takes to start it.
#[derive(Debug)]
pub struct Init {
    pub services: Services,
}

/// What it is told.
#[derive(Debug)]
pub enum Input {
    /// What the core says: a change of the status (the screen's own wiring).
    Core(Event),
    /// An action of this screen's was fired: Sync Now. (Connect Instapaper
    /// Again belongs to the preferences, which open at Accounts.)
    Action(Id),
    /// The timer with this number fired (the screen's own wiring).
    Wake(u64),
    /// The window of the bar became the one in use (the screen's own wiring).
    Active,
    /// The bar came on screen or left it (the screen's own wiring).
    Shown(bool),
    /// The bar was put in a window, or taken out of one (the screen's own
    /// wiring).
    Rooted,
    /// The core took Sync Now (the screen's own wiring).
    Accepted,
    /// The answer of Sync Now, when it was refused (the screen's own wiring).
    Refused(lectern_core::facade::FacadeError),
}

// --- Calm ---------------------------------------------------------------------

/// What matters to the timing of a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A cycle runs.
    Busy,
    /// Nothing runs and nothing is wrong: in sync, or waiting for the first
    /// sync.
    Calm,
    /// No network.
    Offline,
    /// Anything else: a state that the person must know at once.
    Other,
}

impl Smooth for Standing {
    type Kind = Kind;

    fn kind(&self) -> Kind {
        match self {
            Self::Syncing { .. } => Kind::Busy,
            Self::InSync { .. } | Self::NeverSynced => Kind::Calm,
            Self::Offline { .. } => Kind::Offline,
            _ => Kind::Other,
        }
    }

    fn wait(from: Kind, to: Kind) -> Wait {
        match (from, to) {
            (Kind::Calm | Kind::Other, Kind::Busy) => Wait {
                delay: SPINNER_AFTER,
                hold: Duration::ZERO,
            },
            // The end of a cycle waits, for the spinner to be read and for the
            // next cycle that may follow it at once: a push that cuts the
            // downloads goes through "idle" for an instant, and the bar must not
            // say "Synced" in between. A problem that comes while it runs is
            // not made to wait.
            (Kind::Busy, Kind::Calm) => Wait {
                delay: SPINNER_AFTER,
                hold: SPINNER_STAYS,
            },
            // The network that comes and goes is not a bar that does.
            (Kind::Busy, Kind::Offline) => Wait {
                delay: offline::SHOWS_AFTER,
                hold: Duration::ZERO,
            },
            (Kind::Offline, Kind::Busy | Kind::Calm) => Wait {
                delay: offline::GOES_AFTER,
                hold: Duration::ZERO,
            },
            _ => Wait::default(),
        }
    }
}

/// Whether a cycle would go if the network were there: connected, with the
/// switch on and a token that works, or a keyring that Sync Now tries again.
/// What the banner of "no connection" can promise.
pub fn will_sync(standing: &Standing) -> bool {
    matches!(
        standing,
        Standing::InSync { .. }
            | Standing::NeverSynced
            | Standing::Syncing { .. }
            | Standing::KeyringUnavailable(_)
    )
}

/// Whether the action Sync Now (Ctrl+R, its button, its item of Main Menu) is
/// on: with the network, and a cycle that would go. A cycle that runs counts,
/// since the core answers it with Ok. A token that stopped counts too, and
/// the action then opens Preferences at Accounts, as the button of the bar
/// does: with the sections hidden, a key that does nothing and says nothing
/// would be a dead end. Offline, with no account and with the switch off it is
/// off, as the spec says.
pub fn sync_allowed(status: &CoreStatus) -> bool {
    status.network == Network::Online
        && (will_sync(&status.standing())
            || matches!(status.standing(), Standing::TokenStopped { .. }))
}

fn control_of(standing: &Standing) -> Control {
    match standing {
        Standing::NoAccount | Standing::NotSyncing => Control::Nothing,
        Standing::TokenStopped { .. } => Control::ConnectAgain,
        Standing::Syncing { .. } => Control::Spinner,
        Standing::InSync { .. }
        | Standing::NeverSynced
        | Standing::Offline { .. }
        | Standing::KeyringUnavailable(_) => Control::SyncNow,
    }
}

/// What a screen reader is told when the bar changes from `before` to
/// `after`, or nothing. Only one change is worth an interruption: the token
/// that stopped working, which the person must act on and which no other part
/// of the window says. Said once on the way in, never again while it lasts.
pub fn announcement(before: &Standing, after: &Standing) -> Option<String> {
    let stopped = |standing: &Standing| matches!(standing, Standing::TokenStopped { .. });
    (stopped(after) && !stopped(before)).then(|| gettext("Instapaper needs a new token"))
}

#[relm4::component(pub)]
impl SimpleComponent for Status {
    type Init = Init;
    type Input = Input;
    type Output = ();

    view! {
        #[root]
        gtk::Box {
            set_orientation: gtk::Orientation::Horizontal,
            set_spacing: 6,
            set_accessible_role: gtk::AccessibleRole::Group,
            add_css_class: "status-bar",

            gtk::Box {
                set_orientation: gtk::Orientation::Vertical,
                set_hexpand: true,
                set_valign: gtk::Align::Center,

                gtk::Label {
                    add_css_class: "caption",
                    set_xalign: 0.0,
                    set_ellipsize: gtk::pango::EllipsizeMode::End,
                    #[watch]
                    set_label: &model.face.lines.first,
                },
                gtk::Label {
                    add_css_class: "caption",
                    add_css_class: "dimmed",
                    add_css_class: "numeric",
                    set_xalign: 0.0,
                    set_ellipsize: gtk::pango::EllipsizeMode::End,
                    #[watch]
                    set_label: model.face.lines.second.as_deref().unwrap_or_default(),
                    #[watch]
                    set_visible: model.face.lines.second.is_some(),
                },
            },

            // The spinner turns inside the button: what has the focus stays.
            #[name = "sync_now"]
            gtk::Button {
                add_css_class: "flat",
                add_css_class: "image-button",
                add_css_class: "status-sync-now",
                set_valign: gtk::Align::Center,
                // Not the action of the window: that one follows the network
                // as it is, and a button that dims with each blink of it would
                // dim the spinner that turns inside it.
                connect_clicked => Input::Action(Id::SyncNow),
                #[watch]
                set_visible: matches!(model.face.control, Control::SyncNow | Control::Spinner),
                // A click while it turns asks for nothing more.
                #[watch]
                set_can_target: model.face.control == Control::SyncNow,
                #[watch]
                set_sensitive: model.face.sync_sensitive,

                gtk::Box {
                    gtk::Image {
                        set_icon_name: Some("view-refresh-symbolic"),
                        #[watch]
                        set_visible: model.face.control != Control::Spinner,
                    },
                    #[name = "spinner"]
                    adw::Spinner {
                        set_width_request: 16,
                        set_height_request: 16,
                        #[watch]
                        set_visible: model.face.control == Control::Spinner,
                    },
                },
            },

            #[name = "connect_again"]
            gtk::Button {
                add_css_class: "flat",
                add_css_class: "warning",
                set_icon_name: "dialog-warning-symbolic",
                set_valign: gtk::Align::Center,
                set_action_name: Some(&Id::ConnectInstapaperAgain.detailed_name()),
                #[watch]
                set_visible: model.face.control == Control::ConnectAgain,
            },
        }
    }

    fn init(
        init: Self::Init,
        root: Self::Root,
        sender: ComponentSender<Self>,
    ) -> ComponentParts<Self> {
        // A screen that opens late reads the status: the first event of the
        // subscription is a reload that reads it again, which changes nothing.
        let core = init.services.core.status();
        let damper = Damper::new(core.standing(), clock());
        let face = face_of(damper.shown(), &core, wall());
        listen(&init.services.core, &sender, Input::Core);

        let input = sender.input_sender().clone();
        root.connect_map({
            let input = input.clone();
            move |_| {
                let _ = input.send(Input::Shown(true));
            }
        });
        root.connect_unmap({
            let input = input.clone();
            move |_| {
                let _ = input.send(Input::Shown(false));
            }
        });
        root.connect_root_notify({
            let input = input.clone();
            move |_| {
                let _ = input.send(Input::Rooted);
            }
        });
        root.update_property(&[gtk::accessible::Property::Label(&gettext("Sync Status"))]);

        let model = Self {
            services: init.services,
            root: root.clone(),
            core,
            damper,
            face,
            wake: Wake::default(),
            mapped: false,
            asked: Asked::default(),
            window: None,
        };
        let widgets = view_output!();
        Id::SyncNow.set_tooltip(&widgets.sync_now, false);
        Id::ConnectInstapaperAgain.set_tooltip(&widgets.connect_again, false);
        model.enable_sync_now();
        ComponentParts { model, widgets }
    }

    fn update(&mut self, message: Self::Input, sender: ComponentSender<Self>) {
        match message {
            Input::Core(Event::Status(status)) => self.take(status),
            Input::Core(Event::Reload) => {
                self.take(self.services.core.status());
                self.asked.missed(self.core.activity != Activity::Idle);
            }
            Input::Accepted => self.asked.accepted(clock()),
            Input::Core(Event::Sync(event)) => self.on_sync(event),
            Input::Action(Id::SyncNow) => self.sync_now(&sender),
            // What is not the sync's is not this screen's to answer.
            Input::Core(_) | Input::Action(_) => return,
            Input::Wake(token) => self.wake.fired(token),
            Input::Shown(mapped) => self.mapped = mapped,
            Input::Rooted => self.watch_the_window(&sender),
            // The time is read again, which `refresh` does for every message.
            Input::Active => {}
            Input::Refused(error) => {
                self.asked.refused();
                self.services.toasts.error(&error);
            }
        }
        self.refresh(&sender);
    }

    fn shutdown(&mut self, _widgets: &mut Self::Widgets, _output: relm4::Sender<Self::Output>) {
        self.let_go_of_the_window();
    }
}

fn face_of(shown: &Standing, core: &CoreStatus, now: Timestamp) -> Face {
    Face {
        lines: words::lines(shown, core.waiting, now),
        control: control_of(shown),
        // Off while the bar says "offline" (`shell.md`), so that it does not
        // say one thing and offer another; off where the core would refuse.
        // While the spinner turns it stays on whatever the network does: the
        // bar holds it, and the key (the action of the window) is the one
        // that follows the network at once.
        sync_sensitive: !matches!(shown, Standing::Offline { .. })
            && (matches!(shown, Standing::Syncing { .. }) || sync_allowed(core)),
    }
}

impl Status {
    /// The core says how the sync stands.
    fn take(&mut self, status: CoreStatus) {
        self.damper.want(clock(), status.standing());
        self.core = status;
    }

    /// What a cycle says: the problem of the one that the person asked for is
    /// told, once; the periodic ones stay silent.
    fn on_sync(&mut self, event: SyncEvent) {
        let problem = match event {
            SyncEvent::Started => {
                self.asked.started(clock());
                return;
            }
            SyncEvent::Ended(summary) => summary.problem,
            SyncEvent::Failed(problem) => Some(problem),
        };
        if let Some(text) = self
            .asked
            .ended(clock(), problem)
            .and_then(|problem| core_words::problem(&problem))
        {
            self.services.toasts.show(Notice::plain(text));
        }
    }

    /// Sync Now, from the button, from Ctrl+R or from Main Menu.
    fn sync_now(&mut self, sender: &ComponentSender<Self>) {
        // A token that stopped: the same thing as the button of the bar.
        if matches!(self.core.standing(), Standing::TokenStopped { .. }) {
            let _ = self
                .root
                .activate_action(&Id::ConnectInstapaperAgain.detailed_name(), None);
            return;
        }
        // Where it cannot be done the action of the window is disabled, and
        // its key and the button with it, so this is not reached; whoever
        // sends it anyway is answered by the core, in its own words.
        self.asked.click(self.core.activity);
        // The click shows its answer at once: what the cycle does next is not
        // made to wait for the delay that spares the periodic ones.
        self.damper.rush(clock(), RUSH);
        let task = self.services.core.sync_now();
        let input = sender.input_sender().clone();
        relm4::spawn_local(async move {
            // Its course and its end are events; only a refusal is an answer.
            // Offline it is a race with the network, since the button is
            // insensitive there: the sentence is the person's all the same.
            let _ = input.send(match task.await {
                Ok(()) => Input::Accepted,
                Err(error) => Input::Refused(error),
            });
        });
    }

    /// Draws what is due, tells what must be told, and arms the one timer.
    fn refresh(&mut self, sender: &ComponentSender<Self>) {
        let before = self.damper.shown().clone();
        let pending = self.damper.settle(clock());
        let now = wall();
        self.face = face_of(self.damper.shown(), &self.core, now);
        if let Some(text) = announcement(&before, self.damper.shown()) {
            announce::say(
                &self.root,
                &text,
                gtk::AccessibleAnnouncementPriority::Medium,
            );
        }
        self.enable_sync_now();

        // The clock moves only what is on screen, and only when it has a time.
        let tick = self
            .mapped
            .then(|| words::last_sync_of(self.damper.shown()))
            .flatten()
            .map(|last| words::Ago::changes_in(last, now));
        let next = match (pending, tick) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        let input = sender.input_sender().clone();
        self.wake.arm(next, pending.is_some(), move |token| {
            let _ = input.send(Input::Wake(token));
        });
    }

    /// Listens to the window the bar is in for the moment it becomes the one in
    /// use: after the machine slept the time on the bar is old, and the bar
    /// never leaves the screen to be read again by being shown.
    fn watch_the_window(&mut self, sender: &ComponentSender<Self>) {
        self.let_go_of_the_window();
        if let Some(window) = self.root.root().and_downcast::<gtk::Window>() {
            let input = sender.input_sender().clone();
            let handler = window.connect_is_active_notify(move |window| {
                if window.is_active() {
                    let _ = input.send(Input::Active);
                }
            });
            self.window = Some((window, handler));
        }
    }

    fn let_go_of_the_window(&mut self) {
        if let Some((window, handler)) = self.window.take() {
            window.disconnect(handler);
        }
    }

    /// Whether Sync Now is on offer: the action of the window, which the
    /// button, the key and Main Menu all go through.
    fn enable_sync_now(&self) {
        use gtk::gio::prelude::*;
        let map = self
            .root
            .root()
            .and_then(|root| root.dynamic_cast::<gtk::gio::ActionMap>().ok());
        if let Some(map) = map {
            catalog::set_enabled(&map, Id::SyncNow, sync_allowed(&self.core));
        }
    }
}

#[cfg(test)]
mod pictures;
#[cfg(test)]
mod tests;
