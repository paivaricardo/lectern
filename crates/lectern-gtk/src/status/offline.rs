// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The banner over the list while there is no connection (TAR-074). The list
//! gives it its place, under the search and over the rows, and knows nothing
//! more of it.
//!
//! Two jobs, both its own:
//!
//! - **It tells the core.** The core does not ask the system whether there is
//!   a network (DEC-045 puts that in the interface): the banner holds the
//!   `GNetworkMonitor`, tells the core the state at the start and each time it
//!   changes, and lets go of the monitor when it is gone.
//! - **It says it.** The banner follows `Status::network`, which the core
//!   publishes after it has been told, so that what the list says is what the
//!   core does (it stopped the cycle, it asks again later).
//!
//! The link of a laptop flaps while it reconnects, and a banner that comes and
//! goes with it would be the thing on screen that moves. A change shows after
//! it has lasted a second (a second and a half to go away), by the damper of
//! this folder. A lasting state is a banner, never a toast (`shell.md`).
//! There is no button: Try Again is the preferences' (`preferences.md`).

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gettextrs::gettext;
use lectern_core::facade::state::{Network, Status as CoreStatus};
use lectern_core::facade::Event;
use relm4::gtk::gio;
use relm4::gtk::glib::SignalHandlerId;
use relm4::{adw, gtk, ComponentParts, ComponentSender, SimpleComponent};

use gtk::prelude::*;

use super::damper::{Damper, Smooth, Wait};
use super::wake::{clock, Wake};
use super::{announce, will_sync};
use crate::contract::Services;
use crate::core::listen;

/// An offline state must have lasted this long to be shown.
pub const SHOWS_AFTER: Duration = Duration::from_millis(1000);
/// And an online one this long, to take the banner away.
pub const GOES_AFTER: Duration = Duration::from_millis(1500);

/// What the banner says of the link, with whether the changes will be sent
/// when it comes back (a connected account with the switch on and a token
/// that works).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Link {
    Up,
    Down { changes_follow: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Up,
    Down,
}

impl Smooth for Link {
    type Kind = Side;

    fn kind(&self) -> Side {
        match self {
            Self::Up => Side::Up,
            Self::Down { .. } => Side::Down,
        }
    }

    fn wait(from: Side, to: Side) -> Wait {
        match (from, to) {
            (Side::Up, Side::Down) => Wait {
                delay: SHOWS_AFTER,
                hold: Duration::ZERO,
            },
            (Side::Down, Side::Up) => Wait {
                delay: GOES_AFTER,
                hold: Duration::ZERO,
            },
            _ => Wait::default(),
        }
    }
}

/// The link, as the status of the core says it.
pub fn link_of(status: &CoreStatus) -> Link {
    if status.network == Network::Online {
        return Link::Up;
    }
    // With the network back, would the changes go? The standing says it.
    let mut back = status.clone();
    back.network = Network::Online;
    Link::Down {
        changes_follow: will_sync(&back.standing()),
    }
}

/// What the banner reads, or `None` while it is away.
pub fn title(link: Link) -> Option<String> {
    match link {
        Link::Up => None,
        Link::Down {
            changes_follow: true,
        } => Some(gettext("You’re offline. Changes sync when you reconnect.")),
        // With nothing to sync, the promise would be false.
        Link::Down {
            changes_follow: false,
        } => Some(gettext("You’re offline.")),
    }
}

/// What the system's monitor says, as the core takes it.
pub fn network_of(available: bool) -> Network {
    if available {
        Network::Online
    } else {
        Network::Offline
    }
}

/// The banner.
pub struct Offline {
    services: Services,
    damper: Damper<Link>,
    /// What the banner reads now: its sentence, and whether it is out.
    title: String,
    revealed: bool,
    wake: Wake,
    monitor: Option<(gio::NetworkMonitor, SignalHandlerId)>,
    root: adw::Banner,
}

/// What it takes to start it.
#[derive(Debug)]
pub struct Init {
    pub services: Services,
}

/// What it is told.
#[derive(Debug)]
pub enum Input {
    /// What the core says (the banner's own wiring).
    Core(Event),
    /// The timer fired (the banner's own wiring).
    Wake(u64),
}

#[relm4::component(pub)]
impl SimpleComponent for Offline {
    type Init = Init;
    type Input = Input;
    type Output = ();

    view! {
        #[root]
        adw::Banner {
            add_css_class: "status-banner",
            #[watch]
            set_title: &model.title,
            #[watch]
            set_revealed: model.revealed,
        }
    }

    fn init(
        init: Self::Init,
        root: Self::Root,
        sender: ComponentSender<Self>,
    ) -> ComponentParts<Self> {
        let status = init.services.core.status();
        let link = link_of(&status);
        let damper = Damper::new(link, clock());
        listen(&init.services.core, &sender, Input::Core);

        let monitor = Some(watch_the_network(&init.services));

        let model = Self {
            services: init.services,
            title: title(link).unwrap_or_default(),
            revealed: link != Link::Up,
            damper,
            wake: Wake::default(),
            monitor,
            root: root.clone(),
        };
        let widgets = view_output!();
        ComponentParts { model, widgets }
    }

    fn update(&mut self, message: Self::Input, sender: ComponentSender<Self>) {
        match message {
            Input::Core(Event::Status(status)) => self.damper.want(clock(), link_of(&status)),
            Input::Core(Event::Reload) => self
                .damper
                .want(clock(), link_of(&self.services.core.status())),
            Input::Core(_) => return,
            Input::Wake(token) => self.wake.fired(token),
        }
        let pending = self.damper.settle(clock());
        let link = *self.damper.shown();
        let revealed = link != Link::Up;
        // The sentence stays while the banner leaves, so that it does not
        // empty itself on the way out.
        if let Some(title) = title(link) {
            self.title = title;
        }
        if revealed && !self.revealed {
            // Once, as it comes: a lasting state, not each step to it.
            announce::say(
                &self.root,
                &self.title,
                gtk::AccessibleAnnouncementPriority::Low,
            );
        }
        self.revealed = revealed;
        let input = sender.input_sender().clone();
        self.wake.arm(pending, true, move |token| {
            let _ = input.send(Input::Wake(token));
        });
    }

    fn shutdown(&mut self, _widgets: &mut Self::Widgets, _output: relm4::Sender<Self::Output>) {
        if let Some((monitor, handler)) = self.monitor.take() {
            monitor.disconnect(handler);
        }
    }
}

/// Tells the core how the network is now, and each time it changes.
fn watch_the_network(services: &Services) -> (gio::NetworkMonitor, SignalHandlerId) {
    let monitor = gio::NetworkMonitor::default();
    let told = Rc::new(Cell::new(None));
    let tell = {
        let core = services.core.clone();
        move |available: bool| {
            let network = network_of(available);
            if told.replace(Some(network)) != Some(network) {
                core.set_network(network);
            }
        }
    };
    tell(monitor.is_network_available());
    let handler = monitor.connect_network_changed(move |_, available| tell(available));
    (monitor, handler)
}

#[cfg(test)]
mod tests;
