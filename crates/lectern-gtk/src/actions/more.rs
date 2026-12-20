// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! More Actions (TAR-069): the menu at the end of the reader's header.
//!
//! It is a component of its own because it stays at the top when the window is
//! narrow, while Archive, Favorite and Edit Tags (`ItemActions`) go to the
//! bottom bar. It holds the Move to Folder… popover (`folders`), which hangs
//! from this button and opens when the menu item is chosen.

use relm4::{
    gtk, Component, ComponentController, ComponentParts, ComponentSender, Controller,
    SimpleComponent,
};

use gtk::{gio, prelude::*};

use super::catalog::Id;
use crate::contract::{OpenItem, Services};
use crate::folders::{self, MoveToFolder};

/// The button, its menu and the popover of Move to Folder….
pub struct MoreActions {
    item: Option<OpenItem>,
    move_to_folder: Controller<MoveToFolder>,
}

#[cfg(test)]
impl MoreActions {
    /// The article that the Move to Folder… popover has heard of.
    pub(super) fn popover_item(&self) -> Option<crate::contract::ItemId> {
        self.move_to_folder.model().item()
    }
}

/// What it takes to start it.
#[derive(Debug)]
pub struct Init {
    pub services: Services,
}

/// What it is told.
#[derive(Debug)]
pub enum Input {
    /// The item the menu acts on, `None` when nothing is open.
    Item(Option<OpenItem>),
    /// An action of the menu's was fired: Move to Folder… opens the popover.
    Action(Id),
    /// Passed through to the Move to Folder… popover.
    Folders(folders::MoveInput),
}

#[relm4::component(pub)]
impl SimpleComponent for MoreActions {
    type Init = Init;
    type Input = Input;
    type Output = ();

    view! {
        gtk::MenuButton {
            set_icon_name: "view-more-symbolic",
            // Delete is in the destructive color (`actions.css`).
            add_css_class: "actions-more",
            set_menu_model: Some(&menu()),
            #[watch]
            set_sensitive: model.item.is_some(),
        }
    }

    fn init(
        init: Self::Init,
        root: Self::Root,
        _sender: ComponentSender<Self>,
    ) -> ComponentParts<Self> {
        let move_to_folder = MoveToFolder::builder()
            .launch(folders::MoveInit {
                services: init.services,
            })
            .detach();
        let model = Self {
            item: None,
            move_to_folder,
        };
        let widgets = view_output!();
        Id::MoreActions.set_tooltip(&root, false);

        // The popover hangs from the same button, and GTK warns, and may draw
        // a dead popover, if the button goes first: it leaves at the button's
        // own end.
        let popover = model.move_to_folder.widget().clone();
        popover.set_parent(&root);
        root.connect_destroy(move |_| popover.unparent());
        ComponentParts { model, widgets }
    }

    fn update(&mut self, message: Self::Input, _sender: ComponentSender<Self>) {
        match message {
            Input::Item(item) => {
                self.item = item;
                // The popover moves the article that is open.
                self.move_to_folder
                    .emit(folders::MoveInput::Item(item.map(|item| item.id)));
            }
            Input::Folders(message) => self.move_to_folder.emit(message),
            // The key and the menu item reach the popover from the window
            // (`Input::Folders`), once each: nothing to forward here.
            Input::Action(_) => {}
        }
    }
}

/// The menu of More Actions (`shell.md`, "Menus"): what has a button in the
/// header is not repeated here. A dash divides the groups.
pub(super) fn menu() -> gio::Menu {
    let menu = gio::Menu::new();
    let browser = gio::Menu::new();
    browser.append_item(&item(Id::OpenInBrowser));
    browser.append_item(&item(Id::CopyLink));
    menu.append_section(None, &browser);
    let organize = gio::Menu::new();
    organize.append_item(&item(Id::MoveToFolder));
    menu.append_section(None, &organize);
    let destroy = gio::Menu::new();
    destroy.append_item(&item(Id::Delete));
    menu.append_section(None, &destroy);
    menu
}

/// A menu item that shows its key. Delete is a typed key, which the
/// application does not install as an accelerator, so GTK would not write it
/// beside the item: the `accel` attribute says it, for the eye only.
fn item(id: Id) -> gio::MenuItem {
    let item = id.menu_item();
    if let Some(accel) = id.accels().first() {
        item.set_attribute_value("accel", Some(&(*accel).to_variant()));
    }
    item
}
