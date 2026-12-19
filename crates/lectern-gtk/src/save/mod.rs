// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Save an Article… (TAR-072): the button and its popover, with the address
//! entry, Save and, with an account that syncs, "Save Only in Lectern"
//! (`preferences.md`, "The Save popover").

use relm4::{gtk, ComponentParts, ComponentSender, SimpleComponent};

use crate::actions::catalog::Id;
use crate::contract::Services;

/// The button and its popover.
pub struct Save {
    open: bool,
    /// What the screen asks and listens with (TAR-072): `save_url`, and the
    /// toast of "Article saved", "Already in the Archive" with its button.
    #[expect(dead_code, reason = "the save screen asks the core (TAR-072)")]
    services: Services,
}

/// What it takes to start it.
#[derive(Debug)]
pub struct Init {
    pub services: Services,
}

/// What it is told.
#[derive(Debug)]
pub enum Input {
    /// An action of this screen's was fired: Save an Article… opens the
    /// popover.
    Action(Id),
}

#[relm4::component(pub)]
impl SimpleComponent for Save {
    type Init = Init;
    type Input = Input;
    type Output = ();

    view! {
        gtk::MenuButton {
            set_icon_name: "list-add-symbolic",
            #[watch]
            set_active: model.open,
        }
    }

    fn init(
        init: Self::Init,
        root: Self::Root,
        _sender: ComponentSender<Self>,
    ) -> ComponentParts<Self> {
        let model = Self {
            open: false,
            services: init.services,
        };
        Id::SaveArticle.set_tooltip(&root, false);
        let widgets = view_output!();
        ComponentParts { model, widgets }
    }

    fn update(&mut self, message: Self::Input, _sender: ComponentSender<Self>) {
        match message {
            Input::Action(Id::SaveArticle) => self.open = true,
            Input::Action(_) => {}
        }
    }
}
