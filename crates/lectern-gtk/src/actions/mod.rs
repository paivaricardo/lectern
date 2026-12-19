// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The actions of an article (TAR-069): Archive and Move to Inbox, Favorite,
//! Delete, Open in Browser, Copy Link, More Actions, and the undo list that
//! Ctrl+Z walks.
//!
//! `catalog` is the contract (every action's name, label and key); `undo`
//! holds the types of the undo list. The component below is the group of
//! buttons that the reader's header and its bottom bar show.

pub mod catalog;
pub mod more;

use relm4::{
    gtk, Component, ComponentController, ComponentParts, ComponentSender, Controller,
    SimpleComponent,
};

use gtk::prelude::*;

use crate::contract::{ItemId, OpenItem, Services};
use crate::tags::{self, EditTags};

use catalog::Id;

/// The group of item buttons: Archive, Favorite and Edit Tags.
///
/// Its root is a horizontal box. The reader puts it in its header, and moves
/// it to the bottom bar when the window is narrow. It holds the Edit Tags
/// button, which belongs to `tags`. More Actions is not here: it is a
/// component of its own ([`more::MoreActions`]) that stays in the header.
pub struct ItemActions {
    item: Option<OpenItem>,
    /// What the screen asks and listens with (TAR-069): `move_to`,
    /// `set_liked`, `delete`, `undo` and `undo_last`.
    #[expect(dead_code, reason = "the actions screen asks the core (TAR-069)")]
    services: Services,
    tags: Controller<EditTags>,
}

/// What it takes to start the group.
#[derive(Debug)]
pub struct Init {
    pub services: Services,
}

/// What the group is told.
#[derive(Debug)]
pub enum Input {
    /// The item the buttons act on, `None` when nothing is open. Archive
    /// shows Move to Inbox on an archived item, and Favorite its other icon.
    /// This is also what tells the buttons that the item changed under them
    /// (favorited from the list, archived on the phone): see
    /// `reader::Input::Update`.
    Item(Option<OpenItem>),
    /// An action of this screen's ([`Id::owner`] is `Owner::Actions`) was
    /// fired by a button, a menu or a key.
    Action(Id),
    /// Passed through to the Edit Tags button.
    Tags(tags::Input),
}

/// What the group says.
#[derive(Debug)]
pub enum Output {
    /// The article left the list it was in: select the next one (shell.md,
    /// "One place at a time").
    Left(ItemId),
    /// An action became possible or impossible: enable or disable it.
    Enabled(Id, bool),
}

#[relm4::component(pub)]
impl SimpleComponent for ItemActions {
    type Init = Init;
    type Input = Input;
    type Output = Output;

    view! {
        gtk::Box {
            set_orientation: gtk::Orientation::Horizontal,
            set_spacing: 6,

            gtk::Button {
                set_action_name: Some(&Id::Archive.detailed_name()),
                #[watch]
                set_icon_name: Id::Archive.icon(model.archived()).unwrap_or_default(),
                #[watch]
                set_tooltip_markup: Some(&Id::Archive.tooltip_markup(model.archived())),
                #[watch]
                update_property: &[gtk::accessible::Property::Label(&Id::Archive.name(model.archived()))],
            },
            gtk::Button {
                set_action_name: Some(&Id::Favorite.detailed_name()),
                #[watch]
                set_icon_name: if model.liked() { "starred-symbolic" } else { "star-symbolic" },
                set_tooltip_markup: Some(&Id::Favorite.tooltip_markup(false)),
                update_property: &[gtk::accessible::Property::Label(&Id::Favorite.name(false))],
            },
            append: model.tags.widget(),
        }
    }

    fn init(
        init: Self::Init,
        root: Self::Root,
        _sender: ComponentSender<Self>,
    ) -> ComponentParts<Self> {
        let tags = EditTags::builder()
            .launch(tags::Init {
                services: init.services.clone(),
            })
            .detach();
        let model = Self {
            item: None,
            services: init.services,
            tags,
        };
        let widgets = view_output!();
        ComponentParts { model, widgets }
    }

    fn update(&mut self, message: Self::Input, _sender: ComponentSender<Self>) {
        match message {
            Input::Item(item) => self.item = item,
            Input::Tags(message) => self.tags.emit(message),
            Input::Action(_) => {}
        }
    }
}

impl ItemActions {
    /// Whether the open item is archived: the button then moves it to Inbox.
    fn archived(&self) -> bool {
        self.item.is_some_and(|item| item.archived)
    }

    fn liked(&self) -> bool {
        self.item.is_some_and(|item| item.liked)
    }
}
