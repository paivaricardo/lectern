// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The banner over the list while there is no connection (TAR-074). The list
//! gives it its place, under the search and over the rows, and knows nothing
//! more of it: the banner listens to the core by itself, as the status does.

use relm4::{adw, ComponentParts, ComponentSender, SimpleComponent};

use crate::contract::Services;

/// The banner.
pub struct Offline {
    /// What the banner listens with (TAR-074).
    #[expect(dead_code, reason = "the banner listens to the core (TAR-074)")]
    services: Services,
}

/// What it takes to start it.
#[derive(Debug)]
pub struct Init {
    pub services: Services,
}

#[relm4::component(pub)]
impl SimpleComponent for Offline {
    type Init = Init;
    type Input = ();
    type Output = ();

    view! {
        adw::Banner {
            set_revealed: false,
        }
    }

    fn init(
        init: Self::Init,
        root: Self::Root,
        _sender: ComponentSender<Self>,
    ) -> ComponentParts<Self> {
        let model = Self {
            services: init.services,
        };
        let widgets = view_output!();
        ComponentParts { model, widgets }
    }
}
