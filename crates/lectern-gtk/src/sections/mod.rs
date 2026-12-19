// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The sections pane (TAR-066): the area switcher, each area's sidebar
//! (`AdwSidebar`, with counts and menus on its rows) and the sync status at
//! the bottom.
//!
//! The pane holds the status component and draws the rows of the folders and
//! of the tags from what it asks the core; their dialogs belong to `folders`
//! and `tags`.

pub mod coming;

use gettextrs::gettext;
use relm4::{
    adw, gtk, Component, ComponentController, ComponentParts, ComponentSender, Controller,
    SimpleComponent,
};

use gtk::prelude::*;

use crate::actions::catalog::Id;
use crate::contract::{Area, Layout, Services, View};
use crate::status::{self, Status};

/// The sections pane.
pub struct Sections {
    area: Area,
    view: View,
    layout: Layout,
    /// What the screen asks and listens with (TAR-066).
    #[expect(dead_code, reason = "the sidebar asks the core (TAR-066)")]
    services: Services,
    status: Controller<Status>,
}

/// What it takes to start it.
#[derive(Debug)]
pub struct Init {
    pub area: Area,
    pub view: View,
    pub services: Services,
}

/// What it is told.
#[derive(Debug)]
pub enum Input {
    /// Another area, from Ctrl+1 to Ctrl+4 or the window's restoring of the
    /// last one used.
    Area(Area),
    /// The section that shows, when something other than a click chose it: the
    /// window restoring it, an undo returning to it, a search result. It is
    /// always answered with `Output::ViewChosen`, also when the section is the
    /// one on screen: the window waits for it to select the article there. A
    /// section that no longer exists is answered with Inbox. The one way out is
    /// `Output::GaveUp`, when the person chose another section first.
    Select(View),
    /// The window's arrangement changed: the sidebar goes to page mode in
    /// `Layout::Pages`, and the area switcher moves to a bottom bar.
    Layout(Layout),
    /// An action of this screen's was fired: the four areas.
    Action(Id),
}

/// What it says.
#[derive(Debug)]
pub enum Output {
    /// The person chose an area.
    AreaChosen(Area),
    /// A section is on screen: the person chose it, or `Input::Select` did.
    /// `name` is its title for the header of the list ("Inbox", the name of a
    /// folder or a tag). In `Layout::Pages` the window goes on to the list. A
    /// pane that lies over the list stays: the arrows choose as they walk, and
    /// the person is still on the way.
    ViewChosen { view: View, name: String },
    /// A section was entered, with a click or with Enter, the one on screen
    /// included: the person is done with the sections. The window goes on to
    /// the list, and closes the pane that lay over it. It comes after the
    /// `ViewChosen` of a section that was not on screen.
    Entered,
    /// The person chose another section before the answer of the last
    /// `Input::Select`, which will not come: said before the `ViewChosen` of
    /// theirs. The window forgets what it wanted to do there.
    GaveUp,
    /// The folder or the tag on screen has another name now, from here or from
    /// the phone: only the title of the list changes. `ViewChosen` is for
    /// another section, and takes the selection away.
    Renamed(String),
    /// "Show All Tags (N)" was pressed.
    ShowAllTags,
    /// The menu of a row opened: of a folder, of a tag or of another section.
    /// The window tells the folders and the tags which one their actions are
    /// about. Closing the menu says nothing, since it may come before the
    /// action that was chosen in it.
    MenuOpened(View),
    /// An article was dropped on a row of the sidebar (`contract::drag`): the
    /// window hands it to the folders, which move it.
    Drop {
        item: crate::contract::ItemId,
        to: crate::contract::Destination,
    },
}

#[cfg(test)]
impl Sections {
    /// The arrangement the pane was told, for the tests of the window.
    pub(crate) fn layout(&self) -> Layout {
        self.layout
    }

    /// The section that shows, for the tests of the window.
    pub(crate) fn view(&self) -> View {
        self.view
    }
}

#[relm4::component(pub)]
impl SimpleComponent for Sections {
    type Init = Init;
    type Input = Input;
    type Output = Output;

    view! {
        adw::ToolbarView {
            add_top_bar = &adw::HeaderBar {
                #[wrap(Some)]
                set_title_widget = &adw::WindowTitle {
                    #[watch]
                    set_title: &area_title(model.area),
                },
            },

            #[wrap(Some)]
            set_content = &gtk::Box {
                set_orientation: gtk::Orientation::Vertical,
                set_vexpand: true,
            },

            add_bottom_bar: model.status.widget(),
        }
    }

    fn init(
        init: Self::Init,
        root: Self::Root,
        _sender: ComponentSender<Self>,
    ) -> ComponentParts<Self> {
        let status = Status::builder()
            .launch(status::Init {
                services: init.services.clone(),
            })
            .detach();
        let model = Self {
            area: init.area,
            view: init.view,
            layout: Layout::Split,
            services: init.services,
            status,
        };
        let widgets = view_output!();
        ComponentParts { model, widgets }
    }

    fn update(&mut self, message: Self::Input, sender: ComponentSender<Self>) {
        match message {
            Input::Area(area) => self.area = area,
            Input::Select(view) => {
                self.view = view;
                let _ = sender.output(Output::ViewChosen {
                    view,
                    name: view_name(view),
                });
            }
            Input::Layout(layout) => self.layout = layout,
            Input::Action(Id::AreaDiscover) => self.choose(Area::Discover, &sender),
            Input::Action(Id::AreaToRead) => self.choose(Area::ToRead, &sender),
            Input::Action(Id::AreaDocuments) => self.choose(Area::Documents, &sender),
            Input::Action(Id::AreaBooks) => self.choose(Area::Books, &sender),
            Input::Action(Id::SyncNow) => self.status.emit(status::Input::Action(Id::SyncNow)),
            Input::Action(_) => {}
        }
    }
}

impl Sections {
    fn choose(&mut self, area: Area, sender: &ComponentSender<Self>) {
        self.area = area;
        let _ = sender.output(Output::AreaChosen(area));
    }
}

/// The name of a section for the header of the list. The sidebar knows the
/// title of a folder or a tag (TAR-066 gives it from what it holds); here only
/// the three sections that every library has.
pub(crate) fn view_name(view: View) -> String {
    match view {
        View::Inbox => gettext("Inbox"),
        View::Liked => gettext("Favorites"),
        View::Archive => gettext("Archive"),
        View::Folder(_) | View::Tag(_) => String::new(),
    }
}

/// The title of the pane while the switcher is not in the header.
fn area_title(area: Area) -> String {
    match area {
        Area::Discover => gettext("Discover"),
        Area::ToRead => gettext("To Read"),
        Area::Documents => gettext("My Documents"),
        Area::Books => gettext("Books"),
    }
}
