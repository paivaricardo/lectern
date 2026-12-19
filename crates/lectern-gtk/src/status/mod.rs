// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The status of the sync, at the bottom of the sections pane (TAR-074):
//! two lines and, in the states that have one, a button (`shell.md`, "The area
//! status").
//!
//! It listens to the core by itself: `core.status().standing()` says which of
//! the eight lines to draw, and `Event::Status` says when it changes. Sync Now
//! is its own command (`core.sync_now()`).

pub mod offline;

use gettextrs::gettext;
use lectern_core::facade::state::Standing;
use lectern_core::facade::Event;
use relm4::{gtk, ComponentParts, ComponentSender, RelmWidgetExt, SimpleComponent};

use gtk::prelude::*;

use crate::actions::catalog::Id;
use crate::contract::Services;
use crate::core::listen;

/// The two lines and the button.
pub struct Status {
    services: Services,
    standing: Standing,
}

/// What it takes to start it.
#[derive(Debug)]
pub struct Init {
    pub services: Services,
}

/// What it is told.
#[derive(Debug)]
pub enum Input {
    /// What the core says: a change of the status.
    Core(Event),
    /// An action of this screen's was fired: Sync Now. (Connect Instapaper
    /// Again belongs to the preferences, which open at Accounts.)
    Action(Id),
}

/// The first line of each standing. Only the one with no account is worded
/// here: TAR-074 words the other seven.
fn first_line(standing: &Standing) -> String {
    match standing {
        Standing::NoAccount => gettext("Not connected to Instapaper"),
        _ => String::new(),
    }
}

#[relm4::component(pub)]
impl SimpleComponent for Status {
    type Init = Init;
    type Input = Input;
    type Output = ();

    view! {
        gtk::Box {
            set_orientation: gtk::Orientation::Vertical,
            set_margin_all: 12,

            gtk::Label {
                set_xalign: 0.0,
                set_wrap: true,
                #[watch]
                set_label: &first_line(&model.standing),
                #[watch]
                set_visible: !first_line(&model.standing).is_empty(),
            },
        }
    }

    fn init(
        init: Self::Init,
        root: Self::Root,
        sender: ComponentSender<Self>,
    ) -> ComponentParts<Self> {
        listen(&init.services.core, &sender, Input::Core);
        let model = Self {
            standing: init.services.core.status().standing(),
            services: init.services,
        };
        let widgets = view_output!();
        ComponentParts { model, widgets }
    }

    fn update(&mut self, message: Self::Input, _sender: ComponentSender<Self>) {
        match message {
            Input::Core(Event::Status(status)) => self.standing = status.standing(),
            Input::Core(Event::Reload) => self.standing = self.services.core.status().standing(),
            Input::Action(Id::SyncNow) => {
                // Offline the button is insensitive, so a refusal here is a
                // race: the sentence is the person's.
                let toasts = self.services.toasts.clone();
                let task = self.services.core.sync_now();
                relm4::spawn_local(async move {
                    if let Err(error) = task.await {
                        toasts.error(&error);
                    }
                });
            }
            Input::Core(_) | Input::Action(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn with_no_account_the_status_says_so() {
        assert_eq!(
            first_line(&Standing::NoAccount),
            "Not connected to Instapaper"
        );
    }
}
