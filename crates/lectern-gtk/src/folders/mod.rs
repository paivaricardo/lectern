// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Folders on the screens (TAR-071): New Folder…, Rename Folder… (only for a
//! folder that is only in Lectern), Delete Folder with Undo, and the Move to
//! Folder… popover, which lists Inbox and the folders that can take the
//! article and says why the others cannot (`shell.md`, "Folders").
//!
//! The rows of the sidebar are drawn by `sections`; this screen owns the
//! dialogs and the popover.

use relm4::{adw, gtk, ComponentParts, ComponentSender, SimpleComponent};

use crate::actions::catalog::Id;
use crate::contract::{Destination, FolderId, ItemId, Services};

/// The dialogs of folders: New Folder… and Rename Folder….
///
/// Its root is the dialog; the window presents it when an action asks.
pub struct Folders {
    target: Option<FolderId>,
    /// What the screen asks and listens with (TAR-071): the commands of the
    /// folders, with the sentences of a name that is taken.
    #[expect(dead_code, reason = "the folders screen asks the core (TAR-071)")]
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
    /// An action of this screen's was fired: New Folder…, Rename Folder… and
    /// Delete Folder act on `target`, the folder whose row opened the menu.
    Action(Id),
    /// The folder that the sidebar's menu opened on, from the `setup-menu`
    /// of its row (`sections` builds that menu from the catalog: Rename
    /// Folder…, Move Up, Move Down, Delete Folder); `None` when the menu
    /// closed. Move Up and Move Down are `core.reorder_folders`.
    Target(Option<FolderId>),
    /// An article was dropped on a row of the sidebar (`contract::drag`):
    /// Inbox, the Archive or a folder.
    Drop { item: ItemId, to: Destination },
}

/// What it says.
#[derive(Debug)]
pub enum Output {
    /// The dialog has what it needs to show: the window presents it. The
    /// dialogs of the app are presented by the window, from what the screen
    /// hands over, so that no screen reaches for the window.
    Present,
}

#[cfg(test)]
impl Folders {
    /// The folder that the actions are about, for the tests of the window.
    pub(crate) fn target(&self) -> Option<FolderId> {
        self.target
    }
}

#[relm4::component(pub)]
impl SimpleComponent for Folders {
    type Init = Init;
    type Input = Input;
    type Output = Output;

    view! {
        adw::Dialog {}
    }

    fn init(
        init: Self::Init,
        root: Self::Root,
        _sender: ComponentSender<Self>,
    ) -> ComponentParts<Self> {
        let model = Self {
            target: None,
            services: init.services,
        };
        let widgets = view_output!();
        ComponentParts { model, widgets }
    }

    fn update(&mut self, message: Self::Input, sender: ComponentSender<Self>) {
        match message {
            Input::Target(target) => self.target = target,
            // New Folder… and Rename Folder… open the dialog.
            Input::Action(Id::NewFolder | Id::RenameFolder) => {
                let _ = sender.output(Output::Present);
            }
            Input::Action(_) | Input::Drop { .. } => {}
        }
    }
}

/// The Move to Folder… popover: Inbox, and the folders that can take the
/// article, with the one it is in checked.
pub struct MoveToFolder {
    item: Option<ItemId>,
    /// What the screen asks and listens with (TAR-071): `move_choices` and
    /// `move_to`.
    #[expect(dead_code, reason = "the popover asks the core (TAR-071)")]
    services: Services,
}

/// What it takes to start it.
#[derive(Debug)]
pub struct MoveInit {
    pub services: Services,
}

/// What it is told.
#[derive(Debug)]
pub enum MoveInput {
    /// The article to move. The popover asks the core where it can go
    /// (`move_choices`): the folders that can take it first, then the rest,
    /// so that a line says why they are left out.
    Item(Option<ItemId>),
    /// An action of this screen's was fired: Move to Folder… opens it.
    Action(Id),
}

#[relm4::component(pub)]
impl SimpleComponent for MoveToFolder {
    type Init = MoveInit;
    type Input = MoveInput;
    type Output = ();

    view! {
        gtk::Popover {}
    }

    fn init(
        init: Self::Init,
        root: Self::Root,
        _sender: ComponentSender<Self>,
    ) -> ComponentParts<Self> {
        let model = Self {
            item: None,
            services: init.services,
        };
        let widgets = view_output!();
        ComponentParts { model, widgets }
    }

    fn update(&mut self, message: Self::Input, _sender: ComponentSender<Self>) {
        match message {
            MoveInput::Item(item) => self.item = item,
            MoveInput::Action(_) => {}
        }
    }
}
