// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Tags on the screens (TAR-070): the Edit Tags popover (T) with the
//! article's tags, the entry with suggestions and the creation of one that
//! does not exist, and Rename Tag… on the sidebar's tag rows.
//!
//! There is no Delete Tag: Instapaper's API has none, and a tag without
//! articles leaves the list by itself.

use relm4::{gtk, ComponentParts, ComponentSender, SimpleComponent};

use gtk::prelude::*;

use crate::actions::catalog::Id;
use crate::contract::{ItemId, Services, TagId};

/// The button and its popover.
pub struct EditTags {
    item: Option<ItemId>,
    /// The tag whose row opened the menu of the sidebar.
    target: Option<TagId>,
    /// What the screen asks and listens with (TAR-070).
    #[expect(dead_code, reason = "the tags screen asks the core (TAR-070)")]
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
    /// The item whose tags the popover edits. The screen asks the core for
    /// its tags and for the suggestions (`core.tags(prefix, limit)`).
    Item(Option<ItemId>),
    /// The tag whose row opened the menu of the sidebar (from its
    /// `setup-menu`), `None` when the menu closed: Rename Tag… acts on it.
    ///
    /// The popover of Edit Tags (T) hangs from the Edit Tags button wherever
    /// it is: in the header, or in the bottom bar when the window is narrow.
    Target(Option<TagId>),
    /// An action of this screen's was fired: Edit Tags opens the popover,
    /// Rename Tag… opens the dialog of the tag whose row opened the menu.
    Action(Id),
}

#[relm4::component(pub)]
impl SimpleComponent for EditTags {
    type Init = Init;
    type Input = Input;
    type Output = ();

    view! {
        gtk::MenuButton {
            set_icon_name: "tag-symbolic",
            #[watch]
            set_sensitive: model.item.is_some(),
        }
    }

    fn init(
        init: Self::Init,
        root: Self::Root,
        _sender: ComponentSender<Self>,
    ) -> ComponentParts<Self> {
        let model = Self {
            item: None,
            target: None,
            services: init.services,
        };
        Id::EditTags.set_tooltip(&root, false);
        let widgets = view_output!();
        ComponentParts { model, widgets }
    }

    fn update(&mut self, message: Self::Input, _sender: ComponentSender<Self>) {
        match message {
            Input::Item(item) => self.item = item,
            Input::Target(target) => self.target = target,
            Input::Action(_) => {}
        }
    }
}
