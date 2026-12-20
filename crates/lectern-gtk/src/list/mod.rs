// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The article list (TAR-067): one section of To Read at a time, fast with
//! thousands of rows, with its header (Toggle Sidebar, Search, Save an
//! Article…, Main Menu), the search bar (TAR-068) and the empty states.

pub mod search;

use relm4::{
    adw, gtk, Component, ComponentController, ComponentParts, ComponentSender, Controller,
    SimpleComponent,
};

use adw::prelude::*;

use crate::actions::catalog::Id;
use crate::contract::{Area, ItemId, Layout, OpenItem, Services, View};
use crate::save::{self, Save};
use crate::sections::{coming, view_name};
use crate::status::offline::{self, Offline};
use crate::window::main_menu;

use search::SearchBar;

/// The list pane.
pub struct List {
    view: View,
    /// The name of the section, for the title of the header.
    name: String,
    area: Area,
    selected: Option<ItemId>,
    layout: Layout,
    /// What the screen asks and listens with (TAR-067).
    #[expect(dead_code, reason = "the list asks the core (TAR-067)")]
    services: Services,
    save: Controller<Save>,
    search: Controller<SearchBar>,
    offline: Controller<Offline>,
    main_menu: gtk::MenuButton,
    /// The rows, or the page of an area that has no list yet.
    pages: gtk::Stack,
    coming: adw::Bin,
}

/// The two pages of the pane.
const ROWS: &str = "rows";
const COMING: &str = "coming";

/// What it takes to start it.
#[derive(Debug)]
pub struct Init {
    pub view: View,
    pub area: Area,
    pub services: Services,
}

/// What it is told.
#[derive(Debug)]
pub enum Input {
    /// Show another section, with its name for the title (the sidebar knows
    /// the title of a folder or a tag). The list keeps its position and
    /// selection for each section it has shown.
    Show { view: View, name: String },
    /// The section on screen has another name: the title changes, and the rows
    /// and the selection stay.
    Name(String),
    /// Another area. Discover, My Documents and Books come in later stages:
    /// their page, "Coming Later", shows **in this pane** and the reader
    /// stays the quiet empty one (TAR-066).
    Area(Area),
    /// Select an article from outside: an undo returning to it, a result
    /// of a search, the button of a toast. It comes after the `Show` of its
    /// section. The article may not be among the rows yet (it is further down,
    /// or the event that brings it back is on its way): the list remembers it
    /// until it comes, until the person chooses another, or until it is known
    /// not to belong here.
    Select(ItemId),
    /// Take the keyboard: the focus goes to the chosen row, or to the first
    /// one, so that the arrows work at once. The rows may not be there yet (the
    /// app has just opened, or the section was just entered): the list
    /// remembers it until they come, and forgets it if the person has put the
    /// focus somewhere else by then.
    Focus,
    /// The window's arrangement changed.
    Layout(Layout),
    /// An action of this screen's was fired: Next and Previous Item, Search,
    /// Main Menu.
    Action(Id),
    /// An action of the save screen's, passed through: it lives in the
    /// header of this pane.
    Save(save::Input),
    /// An article left this section: select the next one.
    Left(ItemId),
    /// What the search bar says, forwarded by the list's own bar.
    Query(String),
    /// The search bar opened or closed.
    SearchOpen(bool),
    /// Put the cursor in the search with its last text (Ctrl+F on a search
    /// that was closed with a text still in it, or the person coming back
    /// from an undo).
    ReopenSearch,
    /// Open the search with this text in it: an undo that returns to a
    /// search (TAR-068, TAR-069).
    Search(String),
}

/// What it says.
#[derive(Debug)]
pub enum Output {
    /// The selection changed. `None`: the section has no articles, or the
    /// selection went away. In the wide layouts the reader shows it.
    Selected(Option<OpenItem>),
    /// Enter, or a click, a tap, in the list: the person means to read it. In
    /// the narrow layout the window goes on to the reader, in the wide ones
    /// the focus moves to it.
    Activated(ItemId),
    /// The text to search for, or `None` when the search ended: the list is
    /// the section again.
    Searching(Option<String>),
    /// A result of the search was chosen and it lives in another section:
    /// the window goes to `view`, where the list selects it (each result
    /// shows its place, `Row::place`).
    Found { item: ItemId, view: View },
    /// The open article changed under the list (favorited here, archived on
    /// the phone): the reader updates its buttons and keeps its place.
    /// `Selected` would reopen it from the top.
    Updated(OpenItem),
}

#[cfg(test)]
impl List {
    /// The article that is selected, for the tests of the window.
    pub(crate) fn selected(&self) -> Option<ItemId> {
        self.selected
    }

    /// The title of the list and the page it shows, for the tests of the window.
    pub(crate) fn heading(&self) -> (&str, Option<gtk::glib::GString>) {
        (&self.name, self.pages.visible_child_name())
    }

    /// The arrangement the list was told, for the tests of the window.
    pub(crate) fn layout(&self) -> Layout {
        self.layout
    }
}

#[relm4::component(pub)]
impl SimpleComponent for List {
    type Init = Init;
    type Input = Input;
    type Output = Output;

    view! {
        adw::ToolbarView {
            add_top_bar = &adw::HeaderBar {
                #[wrap(Some)]
                set_title_widget = &adw::WindowTitle {
                    #[watch]
                    set_title: &model.name,
                },
                pack_end: &model.main_menu,
                pack_end: model.save.widget(),
            },
            add_top_bar: model.search.widget(),
            // The offline banner is TAR-074's; its place is here.
            add_top_bar: model.offline.widget(),

            set_content: Some(&model.pages),
        }
    }

    fn init(
        init: Self::Init,
        root: Self::Root,
        sender: ComponentSender<Self>,
    ) -> ComponentParts<Self> {
        let save = Save::builder()
            .launch(save::Init {
                services: init.services.clone(),
            })
            .detach();
        let search =
            SearchBar::builder()
                .launch(search::Init)
                .forward(sender.input_sender(), |output| match output {
                    search::Output::Query(text) => Input::Query(text),
                    search::Output::Open(open) => Input::SearchOpen(open),
                });
        let offline = Offline::builder()
            .launch(offline::Init {
                services: init.services.clone(),
            })
            .detach();
        let pages = gtk::Stack::builder().vexpand(true).build();
        let rows = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let coming = adw::Bin::new();
        pages.add_named(&rows, Some(ROWS));
        pages.add_named(&coming, Some(COMING));
        let model = Self {
            view: init.view,
            name: view_name(init.view),
            area: init.area,
            selected: None,
            layout: Layout::Split,
            services: init.services,
            save,
            search,
            offline,
            main_menu: main_menu::button(),
            pages,
            coming,
        };
        model.show_area();
        let widgets = view_output!();
        ComponentParts { model, widgets }
    }

    fn update(&mut self, message: Self::Input, sender: ComponentSender<Self>) {
        match message {
            Input::Show { view, name } => {
                self.view = view;
                self.name = name;
                // The rows of the old section go, and the selection with them.
                self.selected = None;
            }
            Input::Name(name) => self.name = name,
            Input::Area(area) => {
                self.area = area;
                self.show_area();
            }
            Input::Select(item) => self.selected = Some(item),
            Input::Layout(layout) => self.layout = layout,
            Input::Action(Id::Search) => self.search.emit(search::Input::Toggle),
            Input::Action(Id::MainMenu) => self.main_menu.popup(),
            // The rows, and the focus on them, come with TAR-067.
            Input::Action(_) | Input::Focus => {}
            Input::Save(message) => self.save.emit(message),
            Input::Left(item) => {
                if self.selected == Some(item) {
                    self.selected = None;
                }
            }
            Input::Query(text) => {
                let _ = sender.output(Output::Searching((!text.is_empty()).then_some(text)));
            }
            Input::SearchOpen(open) => {
                if !open {
                    let _ = sender.output(Output::Searching(None));
                }
            }
            Input::ReopenSearch => self.search.emit(search::Input::Open),
            Input::Search(text) => self.search.emit(search::Input::Text(text)),
        }
    }
}

impl List {
    /// To Read has rows; the other areas have the page that the sidebar's
    /// author wrote for them, until they have a screen of their own.
    fn show_area(&self) {
        if self.area == Area::ToRead {
            self.pages.set_visible_child_name(ROWS);
        } else {
            self.coming.set_child(Some(&coming::page(self.area)));
            self.pages.set_visible_child_name(COMING);
        }
    }
}
