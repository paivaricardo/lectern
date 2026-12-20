// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The article page (TAR-076): the reader's pane, with its header (the item's
//! actions, the title and the time left), the quiet empty state, the states
//! without text and, in its content, the article drawn by the bridge.
//!
//! Stage 4 replaces the bridge with the definitive reader; this pane, its
//! header and its messages stay.

use gettextrs::gettext;
use lectern_core::facade::input::Fraction;
use lectern_core::facade::row::{ArticleText, Row};
use lectern_core::facade::FacadeError;
use lectern_core::library::types::Content as Text;
use relm4::{
    adw, gtk, Component, ComponentController, ComponentParts, ComponentSender, Controller,
    SimpleComponent,
};

use gtk::prelude::*;

use crate::actions::catalog::Id;
use crate::actions::more::{self, MoreActions};
use crate::actions::{self, ItemActions};
use crate::article::bridge::{self, Bridge};
use crate::contract::{Area, ItemId, Layout, OpenItem, Services};
use crate::core::latest::{Latest, Ticket};
use crate::core::words;

/// The reader pane.
pub struct Reader {
    area: Area,
    item: Option<OpenItem>,
    content: Content,
    layout: Layout,
    services: Services,
    /// Only the last article opened counts: the text of the one before, which
    /// comes late, is dropped.
    asked: Latest,
    actions: Controller<ItemActions>,
    more: Controller<MoreActions>,
    bridge: Controller<Bridge>,
}

/// What it takes to start it.
#[derive(Debug)]
pub struct Init {
    /// The area, for the icon of the quiet empty state.
    pub area: Area,
    pub services: Services,
}

/// What the page shows.
#[derive(Debug, Clone, PartialEq)]
pub enum Content {
    /// Nothing is open: "No Article Open".
    Nothing,
    /// The text is being downloaded: "Downloading the article…".
    Downloading,
    /// An archived article that was never opened, with no connection: "Not
    /// Downloaded Yet". Not an error.
    NotDownloaded,
    /// Instapaper has no text for it: the page is the way to read it.
    Unavailable,
    /// The stored text is damaged: Download Again.
    Damaged,
    /// The text could not be read; the sentence is the core's, in the words of
    /// `core::words`.
    Failed(String),
    /// The article.
    Article(Box<Text>),
}

/// The answer to the questions that opening an article asks.
#[derive(Debug)]
pub struct Loaded {
    pub ticket: Ticket,
    pub item: ItemId,
    pub row: Result<Row, FacadeError>,
    pub text: Result<ArticleText, FacadeError>,
}

/// What it is told.
#[derive(Debug)]
pub enum Input {
    /// Another area: the icon of the quiet empty state follows it. The three
    /// areas that come later show their page in the list's pane, and this
    /// one stays the quiet empty page.
    Area(Area),
    /// The item that is open, `None` when nothing is. The reader asks the core
    /// for its text and its place, and shows the state it is in meanwhile.
    Open(Option<OpenItem>),
    /// The item that is open changed under the reader (favorited from the
    /// list, archived on the phone): the buttons follow, and the text and the
    /// place stay. Reopening it would send the person back to the top.
    Update(OpenItem),
    /// The window's arrangement changed: the item's actions go to the bottom
    /// bar in `Layout::Pages`.
    Layout(Layout),
    /// An action of this screen's was fired.
    Action(Id),
    /// An action of the actions screen's, passed through: it lives in the
    /// header of this pane.
    Actions(actions::Input),
    /// An action of the More Actions menu: it stays in the header when the
    /// window is narrow.
    More(more::Input),
    /// The bridge spoke (the reader's own wiring).
    Bridge(bridge::Output),
    /// The core answered what opening asked (the reader's own wiring).
    Loaded(Box<Loaded>),
}

/// What it says.
#[derive(Debug)]
pub enum Output {
    /// A link of the text was pressed: the actions open it in the browser,
    /// after the check of the address.
    Link(String),
    /// The actions screen spoke.
    Actions(actions::Output),
    /// The title of what the page shows now, empty when it shows none: the
    /// window names the reader's page with it, so that the Back button of the
    /// narrow arrangement and a screen reader say which article it is.
    Titled(String),
}

#[cfg(test)]
impl Reader {
    /// The arrangement the pane was told, for the tests of the window.
    pub(crate) fn layout(&self) -> Layout {
        self.layout
    }
}

#[relm4::component(pub)]
impl SimpleComponent for Reader {
    type Init = Init;
    type Input = Input;
    type Output = Output;

    view! {
        adw::ToolbarView {
            add_top_bar = &adw::HeaderBar {
                pack_start: model.actions.widget(),
                pack_end: model.more.widget(),
                #[wrap(Some)]
                set_title_widget = &adw::WindowTitle {
                    #[watch]
                    set_title: &gettext("Reader"),
                },
            },

            #[wrap(Some)]
            set_content = &gtk::Overlay {
                #[wrap(Some)]
                set_child = &adw::StatusPage {
                    add_css_class: "compact",
                    #[watch]
                    set_icon_name: Some(area_icon(model.area)),
                    #[watch]
                    set_title: &state_title(&model.content),
                    #[watch]
                    set_visible: !matches!(model.content, Content::Article(_)),
                },
                add_overlay: model.bridge.widget(),
            },
        }
    }

    fn init(
        init: Self::Init,
        root: Self::Root,
        sender: ComponentSender<Self>,
    ) -> ComponentParts<Self> {
        let actions = ItemActions::builder()
            .launch(actions::Init {
                services: init.services.clone(),
            })
            .forward(sender.output_sender(), Output::Actions);
        let more = MoreActions::builder()
            .launch(more::Init {
                services: init.services.clone(),
            })
            .detach();
        let bridge = Bridge::builder()
            .launch(bridge::Init {
                services: init.services.clone(),
            })
            .forward(sender.input_sender(), Input::Bridge);
        let model = Self {
            area: init.area,
            item: None,
            content: Content::Nothing,
            layout: Layout::Split,
            services: init.services,
            asked: Latest::default(),
            actions,
            more,
            bridge,
        };
        let widgets = view_output!();
        ComponentParts { model, widgets }
    }

    fn update(&mut self, message: Self::Input, sender: ComponentSender<Self>) {
        match message {
            Input::Area(area) => self.area = area,
            Input::Open(item) => self.open(item, &sender),
            Input::Update(item) => {
                if self.item.is_some_and(|open| open.id == item.id) {
                    self.item = Some(item);
                    self.actions.emit(actions::Input::Item(Some(item)));
                    self.more.emit(more::Input::Item(Some(item)));
                }
            }
            Input::Layout(layout) => self.layout = layout,
            Input::Action(_) => {}
            Input::Actions(message) => self.actions.emit(message),
            Input::More(message) => self.more.emit(message),
            Input::Bridge(bridge::Output::Position { item, place, seen }) => {
                // On the item of the message, not the one that is open now.
                if let (Some(place), Some(seen)) = (Fraction::new(place), Fraction::new(seen)) {
                    // Progress is kept for later: no toast if it fails.
                    self.services
                        .core
                        .record_progress(item, place, seen)
                        .detach();
                }
            }
            Input::Bridge(bridge::Output::Link(address)) => {
                let _ = sender.output(Output::Link(address));
            }
            Input::Loaded(loaded) => self.loaded(*loaded, &sender),
        }
    }
}

impl Reader {
    fn open(&mut self, item: Option<OpenItem>, sender: &ComponentSender<Self>) {
        let ticket = self.asked.ask();
        self.item = item;
        self.actions.emit(actions::Input::Item(item));
        self.more.emit(more::Input::Item(item));
        self.bridge.emit(bridge::Input::Clear);
        let _ = sender.output(Output::Titled(String::new()));
        let Some(open) = item else {
            self.content = Content::Nothing;
            return;
        };
        self.content = Content::Downloading;
        let core = self.services.core.clone();
        let (row, text) = (core.item(open.id), core.text(open.id));
        crate::core::ask(sender, async move {
            Input::Loaded(Box::new(Loaded {
                ticket,
                item: open.id,
                row: row.await,
                text: text.await,
            }))
        });
    }

    fn loaded(&mut self, loaded: Loaded, sender: &ComponentSender<Self>) {
        if !self.asked.is_current(loaded.ticket) {
            return;
        }
        if let Ok(row) = &loaded.row {
            let _ = sender.output(Output::Titled(row.item.title.clone().unwrap_or_default()));
        }
        match loaded.text {
            Ok(ArticleText::Ready(text)) => {
                let place = loaded
                    .row
                    .ok()
                    .and_then(|row| row.item.progress.map(|progress| progress.percentage));
                self.bridge.emit(bridge::Input::Show {
                    item: loaded.item,
                    document: text.clone(),
                    place,
                });
                self.content = Content::Article(text);
            }
            Ok(ArticleText::NotDownloaded) => self.content = Content::NotDownloaded,
            Ok(ArticleText::Unavailable) => self.content = Content::Unavailable,
            Ok(ArticleText::Damaged) => self.content = Content::Damaged,
            Err(error) => self.content = Content::Failed(words::sentence(&error)),
        }
    }
}

/// What the page says while there is no article to draw. TAR-076 gives each
/// state its page, with its button (Open in Browser, Download Again); this is
/// the line that tells them apart.
fn state_title(content: &Content) -> String {
    match content {
        Content::Nothing | Content::Article(_) => gettext("No Article Open"),
        Content::Downloading => gettext("Downloading the Article…"),
        Content::NotDownloaded => gettext("Not Downloaded Yet"),
        Content::Unavailable => gettext("No Text for This Article"),
        Content::Damaged => gettext("The Text Is Damaged"),
        Content::Failed(sentence) => sentence.clone(),
    }
}

/// The icon of an area, for the quiet empty state.
fn area_icon(area: Area) -> &'static str {
    match area {
        Area::Discover => "compass-symbolic",
        Area::ToRead => "user-bookmarks-symbolic",
        Area::Documents => "text-x-generic-symbolic",
        Area::Books => "book-symbolic",
    }
}
