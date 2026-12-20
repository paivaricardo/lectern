// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The article page (TAR-076): the reader's pane, with its header (the item's
//! actions, the title and the time left), the quiet empty state, the states
//! without text, the head of the article inside its sheet and, below it, the
//! text that the bridge draws. In a narrow window the item's actions are in a
//! bar at the bottom.
//!
//! The text is the portable reader of Stage 4 (TAR-101): the secure
//! [`ReaderView`] of `webview::`, filled once, in the place where the old
//! bridge was. The old bridge, the sheet that held the head and the sums that
//! gave the head back (`head`, `sheet`, `place`) stay in the tree with no use:
//! TAR-102 removes them all at once.
//!
//! - [`head`], [`sheet`] and [`place`]: the old head of the article, its sheet and the
//!   sums of the old bridge. Nothing uses them any more (TAR-102 removes them);
//!   the head is part of the page now, written by the core.
//! - [`article`]: what the new page does: the style, the opening, the progress,
//!   the keys.
//! - [`phone`]: what to do when another device reads further.
//! - [`line`]: the words under the title.
//! - [`states`]: the pages that have no article to draw.
//! - [`column`]: what the column lends to the modules of Stage 4 that hang
//!   from it, which it calls with an `attach` each (the selection bar, Look
//!   Up, the find bar, the reading settings, the progress line, the page-turn
//!   buttons, fullscreen and Zen mode). They add their own widgets and never
//!   edit this file.
//!
//! # Opening
//!
//! The row and the text are asked together. For the first 300 ms nothing on
//! screen changes (a text that is here comes back in less than that, and a
//! spinner that flashes is worse than a pause); after it, the page says
//! "Downloading the article…". An answer for an article that is no longer the
//! one asked for is dropped.
//!
//! # Progress
//!
//! The page says where the person is (`relocate`), and the core's
//! `ReadingSession` decides what is saved and when (`article.rs`). A failure to
//! write interrupts nothing: it is a line in the log, with no title in it. The
//! core's own change events tell what another device did; see [`phone`].

mod article;
mod column;
#[allow(dead_code, reason = "the old head of the article: TAR-102 removes it")]
mod head;
mod line;
mod phone;
#[allow(dead_code, reason = "the sums of the old bridge: TAR-102 removes them")]
mod place;
mod progress;
#[allow(dead_code, reason = "the sheet of the old bridge: TAR-102 removes it")]
mod sheet;
pub mod state;
mod states;
mod turn_buttons;

pub use column::Column;
use state::State;

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gettextrs::gettext;
use lectern_core::facade::events::{Articles, Came};
use lectern_core::facade::row::{ArticleText, Row};
use lectern_core::facade::state::Network;
use lectern_core::facade::{Event, FacadeError};
use lectern_core::library::types::Content as Text;
use lectern_core::library::LibraryError;
use lectern_core::reader::page::Page;
use lectern_core::reader::progress::ReadingPlace;
use relm4::{
    adw, gtk, Component, ComponentController, ComponentParts, ComponentSender, Controller,
    SimpleComponent,
};

use gtk::prelude::*;

use crate::actions::catalog::Id;
use crate::actions::more::{self, MoreActions};
use crate::actions::{self, ItemActions};
use crate::contract::{Area, ItemId, Layout, OpenItem, Services};
use crate::core::latest::{Latest, Ticket};
use crate::core::{ask, listen, words};
use crate::status::announce;
use crate::webview::view::{self as page_view, ReaderView, ViewHandle};

use phone::Phone;
use states::{Press, States};

/// How long opening an article may take before the page says that it is
/// downloading.
const PATIENCE: Duration = Duration::from_millis(300);

/// How long an article is on the page, with the keyboard in the page, before the
/// screen reader is told its title: J and K through ten articles name the last.
const ANNOUNCE_AFTER: Duration = Duration::from_millis(700);

thread_local! {
    static WAIT: Cell<Duration> = const { Cell::new(PATIENCE) };
}

/// An announcement that is due.
#[cfg(test)]
type Due = Box<dyn FnOnce()>;

#[cfg(test)]
thread_local! {
    /// The announcements that are due, when a test holds them: they wait here
    /// for the test to let them come, once the articles have changed places,
    /// and not for a time that a slow machine can overrun.
    static DUE: std::cell::RefCell<Option<Vec<Due>>> = const { std::cell::RefCell::new(None) };

    /// How long the last announcement that was asked for was told to wait,
    /// whether a test holds the announcements or not.
    static ANNOUNCED_AFTER: Cell<Option<Duration>> = const { Cell::new(None) };
}

/// The reader pane.
pub struct Reader {
    area: Area,
    item: Option<OpenItem>,
    content: Content,
    layout: Layout,
    /// The list shows nothing either: the quiet page says no more.
    list_is_empty: bool,
    services: Services,
    /// What opening the article that was asked for last has got so far.
    opening: Option<Opening>,
    /// Only the last article opened counts: the text of the one before, which
    /// comes late, is dropped.
    asked: Latest,
    /// The same for the rows that the core's events ask for again.
    refreshed: Latest,
    /// The row of the article that is open, for the header and the head.
    row: Option<Row>,
    /// Whether the network is there: the page of an article that is not here
    /// yet asks again when it comes back.
    online: bool,
    /// The article that the page holds.
    shown: Option<ItemId>,
    phone: Phone,
    /// The place that the band on top of the text offers.
    banner: Option<f64>,
    /// What the page said, for the tests that wait in vain.
    #[cfg(test)]
    trace: Vec<String>,
    /// The commands that went to the page, in order, by name.
    #[cfg(test)]
    order: Vec<&'static str>,
    /// The style the page has, and what asked for it last.
    style: article::Style,
    /// Only the last settings that were read are sent.
    styled: Latest,
    /// The progress of the article on the page, with its session.
    reading: Option<article::Reading>,
    /// How many articles were opened, to tell an answer of the article that
    /// left from one of the article that is here.
    openings: u64,
    /// The announcement of the article on the page: one that is replaced before
    /// it is due (J, J, J) is never made.
    heard: Latest,
    /// What that announcement says.
    words: String,
    /// The body of the page, which keeps the keyboard while one page changes
    /// for another.
    body: gtk::Overlay,
    actions: Controller<ItemActions>,
    more: Controller<MoreActions>,
    /// The page of the article: made once, it never loads again, whatever the
    /// window does.
    view: Controller<ReaderView>,
    /// The fonts of the reading settings, to say once that the one that the person
    /// chose is gone.
    fonts: Option<Rc<crate::reading::font_actions::Fonts>>,
    /// What the modules of Stage 4 hear of the article that is open: this
    /// pane keeps it up to date after every message.
    state: Rc<State>,
}

/// What it takes to start it.
pub struct Init {
    /// The area, for the icon of the quiet empty state.
    pub area: Area,
    pub services: Services,
    /// What the page needs when it is not the app's own: the tests give their
    /// resolver and their folder. `None` is the core's door and a folder of the
    /// instance's own.
    pub view: Option<ViewInit>,
}

/// What a test gives the page (see [`Init::view`]).
pub type ViewInit = page_view::Init;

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

/// The two answers that opening asks for, as they come.
struct Opening {
    ticket: Ticket,
    row: Option<Result<Row, FacadeError>>,
    text: Option<Result<ArticleText, FacadeError>>,
    /// The patience ran out: the page says that it is downloading.
    waited: bool,
    /// The page of the article and the place it was left at, asked for when
    /// the text is here.
    page: Option<Result<lectern_core::reader::page::Page, FacadeError>>,
    stored: Option<Result<Option<ReadingPlace>, FacadeError>>,
    asked_page: bool,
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
    /// The page spoke (the reader's own wiring).
    View(page_view::Output),
    // What follows is the reader's own wiring: nobody outside sends it.
    /// The core's row of the article being opened.
    Row(Ticket, Box<Result<Row, FacadeError>>),
    /// The core's text of the article being opened.
    Text(Ticket, Box<Result<ArticleText, FacadeError>>),
    /// The patience of the opening ran out.
    Waited(Ticket),
    /// What the core says.
    Core(Event),
    /// The row, asked for again after a change.
    Refreshed(Ticket, ItemId, Box<Result<Row, FacadeError>>),
    /// Go There, on the band.
    GoThere,
    /// Close, on the band.
    Dismiss,
    /// Download Again, on the page of a damaged text.
    DownloadAgain,
    /// The text of that article was fetched again.
    Redownloaded(ItemId, Result<(), FacadeError>),
    /// Try Again, on the page of a text that could not be read.
    TryAgain,
    /// The page of the article, and where the person was in it (the reader's
    /// own wiring).
    Page(
        Ticket,
        Box<Result<lectern_core::reader::page::Page, FacadeError>>,
    ),
    /// The page asked for again after the pictures came: for the opening.
    PageAgain(
        u64,
        Box<Result<lectern_core::reader::page::Page, FacadeError>>,
    ),
    Stored(Ticket, Box<Result<Option<ReadingPlace>, FacadeError>>),
    /// What the core says of the settings: the style to send.
    Styled(Ticket, Box<article::Asked>),
    /// The colours of the system changed: the style again.
    Restyle,
    /// What the core said of a save of the progress of an opening.
    Saved(article::Saved),
    /// The place that the library holds for an opening, read after an answer.
    Kept(
        u64,
        article::Why,
        Box<Result<Option<ReadingPlace>, FacadeError>>,
    ),
    /// The clock of the session of an opening ran to what it waited for.
    Tick(u64),
    /// The window is the one in use, or is not.
    Active(bool),
    /// A module set the words of the place in the state: the subtitle follows.
    Said,
    /// The list says whether it is empty: the quiet page then says less.
    ListEmpty(bool),
    /// The article has been on the page for long enough to be named to the
    /// screen reader.
    Announce(Ticket, ItemId),
}

/// What it says.
#[derive(Debug)]
pub enum Output {
    /// A link of the text was pressed: the actions open it in the browser,
    /// after the check of the address. The view opens a link of the page itself
    /// now, once: nobody makes this any more (TAR-102 removes it).
    Link(String),
    /// The actions screen spoke.
    Actions(actions::Output),
    /// The title of what the page shows now, empty when it shows none: the
    /// window names the reader's page with it, so that the Back button of the
    /// narrow arrangement and a screen reader say which article it is.
    Titled(String),
}

impl Reader {
    /// What the modules of Stage 4 hear of the article that is open: the
    /// window lends it to the ones that hang from it (`window::frame::Frame`).
    pub(crate) fn state(&self) -> Rc<State> {
        Rc::clone(&self.state)
    }
}

#[cfg(test)]
impl Reader {
    /// The arrangement the pane was told, for the tests of the window.
    pub(crate) fn layout(&self) -> Layout {
        self.layout
    }
}

/// What the tests of the window ask of the page.
#[cfg(test)]
impl Reader {
    /// The article that the page holds.
    pub(crate) fn shown(&self) -> Option<ItemId> {
        self.shown
    }

    /// Where the view is, as a share of the text, as the page last said it.
    pub(crate) fn place(&self) -> Option<f64> {
        self.reading.as_ref().and_then(article::Reading::at)
    }

    /// Whether the person has touched the article since it opened.
    pub(crate) fn touched(&self) -> bool {
        self.phone.is_touched()
    }

    /// Whether the item buttons are on show.
    pub(crate) fn buttons_show(&self) -> bool {
        self.actions.widget().is_visible()
    }

    /// Where the page would open if it were asked for again now.
    pub(crate) fn reopen_place(&self) -> Option<f64> {
        self.reading
            .as_ref()
            .and_then(article::Reading::reopen_place)
    }

    /// Whether the session of the open article has something to wait for on the
    /// clock: a finish that is being counted, or a place that waits its turn.
    /// Not while the clock is stopped (nobody sees the article).
    pub(crate) fn counting(&self) -> bool {
        self.reading
            .as_ref()
            .is_some_and(|reading| reading.session().deadline().is_some())
    }

    /// The `WebView` of the page, for the tests that ask the page something.
    pub(crate) fn view_web(&self) -> Option<webkit6::WebView> {
        self.view.model().web_view()
    }

    /// What the reader holds, for a test that waits in vain.
    pub(crate) fn debug_state(&self) -> String {
        format!(
            "content {}, opening {}, style known {}, reading {}, shown {:?}",
            match &self.content {
                Content::Failed(sentence) => format!("Failed({sentence})"),
                other => format!("{:?}", std::mem::discriminant(other)),
            },
            self.opening.as_ref().map_or_else(
                || "none".to_owned(),
                |o| format!(
                    "row {} text {} page {} stored {} asked {}",
                    o.row.is_some(),
                    o.text.is_some(),
                    o.page.is_some(),
                    o.stored.is_some(),
                    o.asked_page
                )
            ),
            self.style.known(),
            self.reading.is_some(),
            self.shown
        ) + &format!(", trace {:?}", self.trace)
    }

    /// The commands that went to the page, in order, by name.
    pub(crate) fn order(&self) -> Vec<String> {
        self.order.iter().map(|word| (*word).to_owned()).collect()
    }

    /// The size of the text that the page was told, in pixels as the sheet writes it.
    pub(crate) fn font_size(&self) -> Option<String> {
        self.style.font_size()
    }

    /// What the page was told of its style.
    pub(crate) fn style_attrs(&self) -> Option<lectern_core::reader::style::PageAttrs> {
        self.style.attrs()
    }

    /// The person reads down to `place`: what the page says after a gesture.
    pub(crate) fn read_message(visit: u64, place: f64) -> Input {
        Input::View(page_view::Output::Message(
            lectern_core::reader::protocol::Message::Relocate {
                visit,
                place,
                seen: place,
                page: None,
                end_in_view: place >= 0.99,
                moved: true,
                columns: 1,
            },
        ))
    }

    /// The person reads down to `place` in the article that is on the page now.
    pub(crate) fn reads_to(&self, place: f64) -> Input {
        Self::read_message(self.view_handle().visit(), place)
    }

    /// The page of the article, as the window holds it.
    pub(crate) fn view_handle(&self) -> ViewHandle {
        self.view.model().handle()
    }
}

/// The widgets that the page changes as the model changes.
pub struct Widgets {
    root: adw::ToolbarView,
    title: adw::WindowTitle,
    states: States,
    /// Where the item's actions are in the header, and the bar that holds
    /// them when the window is narrow.
    slot: gtk::Box,
    bottom: gtk::Box,
    banner: gtk::Revealer,
}

impl SimpleComponent for Reader {
    type Init = Init;
    type Input = Input;
    type Output = Output;
    type Root = adw::ToolbarView;
    type Widgets = Widgets;

    fn init_root() -> Self::Root {
        let root = adw::ToolbarView::new();
        root.add_css_class("reader");
        root
    }

    fn init(
        init: Self::Init,
        root: Self::Root,
        sender: ComponentSender<Self>,
    ) -> ComponentParts<Self> {
        listen(&init.services.core, &sender, Input::Core);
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
        let view = ReaderView::builder()
            .launch(
                init.view
                    .unwrap_or_else(|| article::own_view(&init.services.core)),
            )
            .forward(sender.input_sender(), Input::View);

        let states = States::new({
            let input = sender.input_sender().clone();
            move |press| {
                let _ = input.send(match press {
                    Press::DownloadAgain => Input::DownloadAgain,
                    Press::TryAgain => Input::TryAgain,
                });
            }
        });
        let title = adw::WindowTitle::new(&gettext("Lectern"), "");
        let slot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        slot.append(actions.widget());
        let header = adw::HeaderBar::new();
        header.pack_start(&slot);
        header.pack_end(more.widget());
        header.set_title_widget(Some(&title));
        let banner = banner(&sender);
        let bottom = adw::HeaderBar::new();
        // The back button is the one at the top.
        bottom.set_show_back_button(false);
        bottom.set_show_start_title_buttons(false);
        bottom.set_show_end_title_buttons(false);
        let bar = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        bar.set_hexpand(true);
        bottom.set_title_widget(Some(&bar));
        bottom.add_css_class("reader-bottom");

        // The pages of the states below, the article over them: the window's
        // tests, and its way into the article, know the content as an overlay.
        let body = gtk::Overlay::new();
        body.set_child(Some(&states.page));
        body.add_overlay(view.widget());
        view.widget().set_visible(false);
        root.add_top_bar(&header);
        root.add_top_bar(&banner);
        root.set_content(Some(&body));
        root.add_bottom_bar(&bottom);
        root.set_reveal_bottom_bars(false);

        // The modules of Stage 4 hang from the column, each by its own hook.
        let state = hang_the_modules(&root, &header, &bar, &body, &init.services, &sender);
        state.set_view(Some(view.model().handle()));

        let online = init.services.core.status().network == Network::Online;
        let mut model = Self {
            area: init.area,
            item: None,
            content: Content::Nothing,
            layout: Layout::Split,
            list_is_empty: false,
            services: init.services,
            opening: None,
            asked: Latest::default(),
            refreshed: Latest::default(),
            row: None,
            online,
            shown: None,
            phone: Phone::default(),
            banner: None,
            #[cfg(test)]
            trace: Vec::new(),
            #[cfg(test)]
            order: Vec::new(),
            style: article::Style::default(),
            styled: Latest::default(),
            reading: None,
            openings: 0,
            heard: Latest::default(),
            words: String::new(),
            body,
            actions,
            more,
            view,
            fonts: None,
            state,
        };
        model.start(&sender);
        let widgets = Widgets {
            root: root.clone(),
            title,
            states,
            slot,
            bottom: bar,
            banner,
        };
        ComponentParts { model, widgets }
    }

    fn update(&mut self, message: Self::Input, sender: ComponentSender<Self>) {
        let page = std::mem::discriminant(&self.content);
        self.handle(message, &sender);
        self.state.set_article(self.item);
        self.state.set_layout(self.layout);
        if std::mem::discriminant(&self.content) != page {
            park(&self.body, self.state.view());
        }
    }

    fn update_view(&self, widgets: &mut Self::Widgets, _sender: ComponentSender<Self>) {
        widgets.title.set_title(&self.title());
        widgets.title.set_subtitle(&self.subtitle());
        widgets
            .states
            .show(&self.content, self.area, self.list_is_empty);
        let article = matches!(self.content, Content::Article(_));
        widgets.states.page.set_visible(!article);
        self.view.widget().set_visible(article);
        // The band goes with the keyboard in it (Go There, Close): it goes to the
        // article, or the toolkit would give it to a label of the text, where
        // the arrows do not scroll.
        let in_the_band = || widgets.root.root().and_then(|root| root.focus());
        if self.banner.is_none() && in_the_band().is_some_and(|it| it.is_ancestor(&widgets.banner))
        {
            if let Some(scroller) = scroller_of(self.body.upcast_ref()) {
                scroller.grab_focus();
            }
        }
        widgets.banner.set_reveal_child(self.banner.is_some());

        // The item's actions are in the header, or at the bottom when narrow;
        // with nothing open they are not there at all.
        let open = self.item.is_some();
        let narrow = self.layout == Layout::Pages;
        let actions = self.actions.widget();
        let home = if narrow {
            &widgets.bottom
        } else {
            &widgets.slot
        };
        if actions.parent().as_ref() != Some(home.upcast_ref()) {
            if let Some(parent) = actions.parent().and_downcast::<gtk::Box>() {
                parent.remove(actions);
            }
            home.prepend(actions);
        }
        actions.set_homogeneous(narrow);
        actions.set_hexpand(narrow);
        actions.set_visible(open);
        self.more.widget().set_visible(open);
        widgets.root.set_reveal_bottom_bars(narrow && open);
    }
}

/// Makes the state of the modules, hangs them from the column, and has the pane
/// told when a module sets the words of the place.
fn hang_the_modules(
    root: &adw::ToolbarView,
    header: &adw::HeaderBar,
    bottom: &gtk::Box,
    body: &gtk::Overlay,
    services: &Services,
    sender: &ComponentSender<Reader>,
) -> Rc<State> {
    let state = State::new();
    column::hang(&Column {
        root,
        header,
        bottom,
        body,
        services,
        state: &state,
    });
    // The words of the place are the subtitle's: the page is told when they
    // change, and not of what it sets itself.
    let seen = std::cell::RefCell::new(None::<String>);
    let input = sender.input_sender().clone();
    state.subscribe(move |state| {
        let place = state.data().place;
        if *seen.borrow() != place {
            seen.replace(place);
            let _ = input.send(Input::Said);
        }
    });
    state
}

/// The first scrolled area on screen under `widget`: where the keyboard goes
/// when the page needs one (the window looks for the same one).
pub(crate) fn scroller_of(widget: &gtk::Widget) -> Option<gtk::ScrolledWindow> {
    if !widget.is_visible() {
        return None;
    }
    if let Some(scroller) = widget.downcast_ref::<gtk::ScrolledWindow>() {
        return Some(scroller.clone());
    }
    let mut child = widget.first_child();
    while let Some(next) = child {
        if let Some(found) = scroller_of(&next) {
            return Some(found);
        }
        child = next.next_sibling();
    }
    None
}

/// The keyboard stays in the page when what it shows changes. The widget that
/// has it may be the one that goes away (the scrolled area of the text, when the
/// page of an article that has none takes its place): GTK then leaves the
/// keyboard nowhere, and the list, which takes what nobody holds, gets it. So
/// before the page changes the keyboard goes to the body of the page, which
/// stays, and when the new page is on screen it goes to that page's scrolled
/// area (the window gives it to the same one when it moves to the article).
/// Where the person put it, in between, it stays.
fn park(body: &gtk::Overlay, view: Option<ViewHandle>) {
    let Some(root) = body.root() else {
        return;
    };
    let Some(focus) = root.focus() else {
        return;
    };
    if focus == *body.upcast_ref::<gtk::Widget>() || !focus.is_ancestor(body) {
        return;
    }
    // Not `grab_focus`: a box passes that on to its first child that takes it.
    // The body takes the keyboard only while it rests there: it is no stop for
    // Tab, and the window's own way into the pane finds the scrolled area.
    body.set_focusable(true);
    root.set_focus(Some(body));
    hand_over(body, view, HAND_OVER_TRIES);
}

/// How many times, a fiftieth of a second apart, the new page is looked for
/// before the keyboard is left on the body: a page that takes five seconds to
/// appear has bigger problems.
const HAND_OVER_TRIES: u32 = 250;

/// Gives the keyboard, from the body, to the scrolled area that is on screen.
fn hand_over(body: &gtk::Overlay, view: Option<ViewHandle>, tries: u32) {
    let body = body.clone();
    gtk::glib::idle_add_local_full(gtk::glib::Priority::LOW, move || {
        // The window's own word, not `has_focus`: that one is false while the
        // window is not the one in use, and the keyboard is still on the body.
        let rests = body
            .root()
            .and_then(|root| root.focus())
            .is_some_and(|focus| focus == *body.upcast_ref::<gtk::Widget>());
        if !rests {
            // The person put it somewhere else, or it is already where it goes.
            body.set_focusable(false);
            return gtk::glib::ControlFlow::Break;
        }
        // The page of the article, when it is on screen, takes the keyboard.
        if let Some(view) = view.as_ref().filter(|view| view.widget().is_mapped()) {
            view.focus();
            body.set_focusable(false);
            return gtk::glib::ControlFlow::Break;
        }
        match scroller_of(body.upcast_ref()) {
            Some(scroller) if scroller.grab_focus() => body.set_focusable(false),
            _ if tries > 0 => {
                let (body, view) = (body.clone(), view.clone());
                gtk::glib::timeout_add_local_once(Duration::from_millis(20), move || {
                    hand_over(&body, view, tries - 1);
                });
            }
            _ => {}
        }
        gtk::glib::ControlFlow::Break
    });
}

/// The band on top of the text that offers the place that another device got
/// to.
fn banner(sender: &ComponentSender<Reader>) -> gtk::Revealer {
    let words = gtk::Label::builder()
        .label(gettext("You read further on another device."))
        .wrap(true)
        .xalign(0.0)
        .hexpand(true)
        .build();
    let go = gtk::Button::builder()
        .label(gettext("Go There"))
        .valign(gtk::Align::Center)
        .css_classes(["flat"])
        .build();
    go.connect_clicked({
        let input = sender.input_sender().clone();
        move |_| {
            let _ = input.send(Input::GoThere);
        }
    });
    let close = gtk::Button::builder()
        .icon_name("window-close-symbolic")
        .valign(gtk::Align::Center)
        .tooltip_text(gettext("Close"))
        .css_classes(["flat", "circular"])
        .build();
    close.update_property(&[gtk::accessible::Property::Label(&gettext("Close"))]);
    close.connect_clicked({
        let input = sender.input_sender().clone();
        move |_| {
            let _ = input.send(Input::Dismiss);
        }
    });
    let band = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    band.add_css_class("reader-banner");
    band.append(&words);
    band.append(&go);
    band.append(&close);
    gtk::Revealer::builder()
        .transition_type(gtk::RevealerTransitionType::SlideDown)
        .child(&band)
        .build()
}

impl Reader {
    // --- What the header says ---

    fn title(&self) -> String {
        match (&self.item, &self.row) {
            (Some(_), Some(row)) => words::title_of(&row.item),
            _ => gettext("Lectern"),
        }
    }

    /// The words under the title: the place's, when a module has set them
    /// ("Page 2 of 6"), else the reader's own.
    fn subtitle(&self) -> String {
        match (&self.item, &self.row) {
            (Some(_), Some(row)) => self
                .state
                .data()
                .place
                .unwrap_or_else(|| line::under_the_title(row)),
            _ => String::new(),
        }
    }

    /// What the window names the reader's page after.
    fn titled(&self, sender: &ComponentSender<Self>) {
        let title = match (&self.item, &self.row) {
            (Some(_), Some(row)) => row.item.title.clone().unwrap_or_default(),
            _ => String::new(),
        };
        let _ = sender.output(Output::Titled(title));
    }

    // --- Opening ---

    fn open(&mut self, item: Option<OpenItem>, sender: &ComponentSender<Self>) {
        let ticket = self.asked.ask();
        self.opening = None;
        self.item = item;
        self.actions.emit(actions::Input::Item(item));
        self.more.emit(more::Input::Item(item));
        // An answer for the row of the article before is not for this one.
        self.refreshed.cancel();
        // What was to be announced is of an article that the person left.
        self.heard.cancel();
        if item.is_some_and(|open| self.shown == Some(open.id)) {
            // It is on the page already (J and then K, before the other came):
            // it stays as the person left it. To open it again would take it to
            // the last place written, and the last second is not written yet.
            self.refresh(sender);
            if let Some(row) = self.row.clone() {
                self.announce_soon(row.item.id, &row, sender);
            }
            return;
        }
        let Some(open) = item else {
            self.settle(Content::Nothing, None);
            self.titled(sender);
            return;
        };
        // For a moment nothing changes on screen: the article before stays, so
        // that a text that is here does not flash a spinner.
        self.opening = Some(Opening {
            ticket,
            row: None,
            text: None,
            waited: false,
            page: None,
            stored: None,
            asked_page: false,
        });
        let core = &self.services.core;
        let (row, text) = (core.item(open.id), core.text(open.id));
        ask(
            sender,
            async move { Input::Row(ticket, Box::new(row.await)) },
        );
        ask(
            sender,
            async move { Input::Text(ticket, Box::new(text.await)) },
        );
        let input = sender.input_sender().clone();
        gtk::glib::timeout_add_local_once(WAIT.with(Cell::get), move || {
            let _ = input.send(Input::Waited(ticket));
        });
    }

    /// Asks for the article again, as it was opened.
    fn reopen(&mut self, sender: &ComponentSender<Self>) {
        let item = self.item;
        self.open(item, sender);
    }

    /// What the opening has, now: the whole of it, or the page that says that
    /// the download goes on.
    fn advance(&mut self, sender: &ComponentSender<Self>) {
        let Some(opening) = self.opening.as_mut() else {
            return;
        };
        if opening.row.is_some() && opening.text.is_some() {
            // A text that is here is shown by its page: it is asked for, with
            // the place the person left it at, and the style must be known
            // (it is sent before the first article).
            let readable = matches!(opening.row, Some(Ok(_)))
                && matches!(opening.text, Some(Ok(ArticleText::Ready(_))));
            if readable {
                if !opening.asked_page {
                    self.ask_page(sender);
                }
                let Some(opening) = self.opening.as_ref() else {
                    return;
                };
                if opening.page.is_none() || opening.stored.is_none() || !self.style.known() {
                    return;
                }
            }
            if let Some(Opening {
                row: Some(row),
                text: Some(text),
                page,
                stored,
                ..
            }) = self.opening.take()
            {
                self.arrived(row, text, page, stored, sender);
            }
            return;
        }
        let Some(opening) = self.opening.as_mut() else {
            return;
        };
        if opening.waited {
            let row = opening
                .row
                .as_ref()
                .and_then(|row| row.as_ref().ok())
                .cloned();
            if self.content != Content::Downloading {
                self.settle(Content::Downloading, None);
            }
            // The page may have been waiting for another article: its name goes.
            let named = self.row.as_ref().map(|row| row.item.id);
            if row.is_some() || named != self.item.map(|open| open.id) {
                self.row = row;
                self.titled(sender);
            }
        }
    }

    /// The row and the text are here.
    fn arrived(
        &mut self,
        row: Result<Row, FacadeError>,
        text: Result<ArticleText, FacadeError>,
        page: Option<Result<Page, FacadeError>>,
        stored: Option<Result<Option<ReadingPlace>, FacadeError>>,
        sender: &ComponentSender<Self>,
    ) {
        let row = match row {
            Ok(row) => row,
            // Not in the library any more (it went while the person chose it):
            // the quiet page, as for a deleted one. The list hears of it too and
            // chooses another; the buttons stay until it does.
            Err(FacadeError::Library(LibraryError::NotFound)) => {
                self.settle(Content::Nothing, None);
                self.titled(sender);
                return;
            }
            Err(error) => {
                self.settle(Content::Failed(words::sentence(&error)), None);
                self.titled(sender);
                return;
            }
        };
        match text {
            Ok(ArticleText::Ready(text)) => match page {
                Some(Ok(page)) => {
                    // A place that cannot be read is no reason not to read.
                    let stored = stored.and_then(Result::ok).flatten();
                    self.present(row, text, &page, stored, sender);
                }
                Some(Err(error)) => {
                    tracing::warn!(?error, "the page of the article could not be made");
                    #[cfg(test)]
                    self.trace.push(format!("page error {error:?}"));
                    self.settle(Content::Failed(words::sentence(&error)), Some(row));
                }
                None => {}
            },
            Ok(ArticleText::NotDownloaded) => self.settle(Content::NotDownloaded, Some(row)),
            Ok(ArticleText::Unavailable) => self.settle(Content::Unavailable, Some(row)),
            Ok(ArticleText::Damaged) => self.settle(Content::Damaged, Some(row)),
            Err(error) => self.settle(Content::Failed(words::sentence(&error)), Some(row)),
        }
        self.titled(sender);
    }

    /// Shows the article: the page opens at the place the person left it at.
    fn present(
        &mut self,
        row: Row,
        text: Box<Text>,
        page: &Page,
        stored: Option<ReadingPlace>,
        sender: &ComponentSender<Self>,
    ) {
        let Some(open) = self.item else {
            return;
        };
        self.leave();
        self.banner = None;
        let place = stored.map(ReadingPlace::place);
        self.phone = Phone::opened_at(place.unwrap_or(0.0));
        self.shown = Some(open.id);
        self.warn_if_the_font_is_missing();
        let header = article::header_of(&row, text.words);
        let pictures = !text.images.is_empty();
        self.begin(open.id, stored, page, header, pictures, sender);
        self.announce_soon(open.id, &row, sender);
        self.row = Some(row);
        self.content = Content::Article(text);
    }

    /// The notice of the font that is gone, once in a session for each font: the
    /// reader shows Literata meanwhile.
    fn warn_if_the_font_is_missing(&mut self) {
        let services = &self.services;
        let fonts = self
            .fonts
            .get_or_insert_with(|| crate::reading::font_actions::Fonts::of(services))
            .clone();
        relm4::spawn_local(async move { fonts.warn_if_missing().await });
    }

    /// With the keyboard inside the page (J and K in the article) nothing says
    /// that another article is here: the screen reader is told its title, once
    /// the article has stayed. With the keyboard in the list the row is read
    /// already, and a keyboard that is on its way into the page reads the
    /// scrolled area, which is named for the article.
    fn announce_soon(&mut self, item: ItemId, row: &Row, sender: &ComponentSender<Self>) {
        let ticket = self.heard.ask();
        if !self.keyboard_is_here() {
            return;
        }
        self.words = words::title_of(&row.item);
        let input = sender.input_sender().clone();
        let due = move || {
            let _ = input.send(Input::Announce(ticket, item));
        };
        let delay = ANNOUNCE_AFTER;
        #[cfg(test)]
        ANNOUNCED_AFTER.set(Some(delay));
        #[cfg(test)]
        let Some(due) = DUE.with_borrow_mut(|held| match held {
            Some(held) => {
                held.push(Box::new(due));
                None
            }
            None => Some(due),
        }) else {
            return;
        };
        gtk::glib::timeout_add_local_once(delay, due);
    }

    fn announced(&mut self, ticket: Ticket, item: ItemId) {
        if !self.heard.is_current(ticket) || self.shown != Some(item) || !self.keyboard_is_here() {
            return;
        }
        announce::say(
            &self.body,
            &self.words,
            gtk::AccessibleAnnouncementPriority::Medium,
        );
    }

    /// Whether the keyboard is on something inside the body of the page.
    fn keyboard_is_here(&self) -> bool {
        self.body
            .root()
            .and_then(|root| root.focus())
            .is_some_and(|focus| {
                focus == *self.body.upcast_ref::<gtk::Widget>() || focus.is_ancestor(&self.body)
            })
    }

    /// A page with no article to draw: the page that was open is let go, and
    /// its place, if the person had one, is saved first.
    fn settle(&mut self, content: Content, row: Option<Row>) {
        self.leave();
        self.heard.cancel();
        self.banner = None;
        self.phone = Phone::default();
        self.shown = None;
        self.content = content;
        self.row = row;
    }

    /// The article was deleted: the page is empty again.
    fn gone(&mut self, sender: &ComponentSender<Self>) {
        self.asked.cancel();
        self.opening = None;
        self.item = None;
        self.actions.emit(actions::Input::Item(None));
        self.more.emit(more::Input::Item(None));
        self.settle(Content::Nothing, None);
        self.titled(sender);
    }

    // --- Downloading again ---

    fn download_again(&mut self, sender: &ComponentSender<Self>) {
        let Some(open) = self.item else {
            return;
        };
        self.content = Content::Downloading;
        let task = self.services.core.download_again(open.id);
        ask(
            sender,
            async move { Input::Redownloaded(open.id, task.await) },
        );
    }

    fn redownloaded(
        &mut self,
        item: ItemId,
        answer: Result<(), FacadeError>,
        sender: &ComponentSender<Self>,
    ) {
        // The page that asked is the page that is told: the person may have gone
        // to another article and come back, and what is on screen by now is not
        // waiting for this answer.
        if self.item.map(|open| open.id) != Some(item) || self.content != Content::Downloading {
            return;
        }
        match answer {
            Ok(()) => self.reopen(sender),
            Err(error) => {
                self.services.toasts.error(&error);
                self.content = Content::Damaged;
            }
        }
    }

    // --- What the core says ---

    fn on_event(&mut self, event: &Event, sender: &ComponentSender<Self>) {
        // The settings, the fonts included: one event for each write.
        if matches!(event, Event::ReaderSettingsChanged) {
            self.restyle(sender);
        }
        let Some(open) = self.item else {
            // Nothing is open; but the network still moves.
            if let Event::Status(status) = event {
                self.online = status.network == Network::Online;
            }
            return;
        };
        match event {
            // Where the list does not know what changed, the row is asked again.
            Event::Reload | Event::Articles(Articles::Unknown) => self.refresh(sender),
            Event::Articles(Articles::Changed { items }) if items.contains(&open.id) => {
                self.refresh(sender);
            }
            Event::Articles(Articles::Removed { items }) if items.contains(&open.id) => {
                self.gone(sender);
            }
            Event::Downloaded {
                item,
                came: Came::Text,
            } if *item == open.id => {
                // What was missing is here: an article that has a text on its
                // page asks for it again, by itself.
                // One that is being opened may have asked before the text came.
                if self.opening.is_some()
                    || matches!(
                        self.content,
                        Content::NotDownloaded
                            | Content::Unavailable
                            | Content::Damaged
                            | Content::Failed(_)
                    )
                {
                    self.reopen(sender);
                }
            }
            Event::Downloaded {
                item,
                came: Came::Images,
            } if *item == open.id => self.images_came(sender),
            Event::Status(status) => {
                let online = status.network == Network::Online;
                let back = online && !self.online;
                self.online = online;
                if back
                    && (self.opening.is_some()
                        || matches!(self.content, Content::NotDownloaded | Content::Failed(_)))
                {
                    self.reopen(sender);
                }
            }
            _ => {}
        }
    }

    /// Asks for the row of the open article again.
    fn refresh(&mut self, sender: &ComponentSender<Self>) {
        let Some(open) = self.item else {
            return;
        };
        if let Some(opening) = self.opening.as_mut() {
            // A row that is still on its way is as new as this one. One that came
            // already, while the text downloads, is older: it is asked again.
            if opening.row.take().is_some() {
                let ticket = opening.ticket;
                let answer = self.services.core.item(open.id);
                ask(
                    sender,
                    async move { Input::Row(ticket, Box::new(answer.await)) },
                );
            }
            return;
        }
        let ticket = self.refreshed.ask();
        let answer = self.services.core.item(open.id);
        ask(sender, async move {
            Input::Refreshed(ticket, open.id, Box::new(answer.await))
        });
    }

    fn refreshed(
        &mut self,
        ticket: Ticket,
        item: ItemId,
        answer: Result<Row, FacadeError>,
        sender: &ComponentSender<Self>,
    ) {
        // The ticket is the first guard; the article the answer is about is the
        // second, for the one that the ticket does not know of.
        if !self.refreshed.is_current(ticket) || self.item.map(|open| open.id) != Some(item) {
            return;
        }
        match answer {
            Ok(row) if row.item.id == item => self.on_row(row, sender),
            Err(FacadeError::Library(LibraryError::NotFound)) => self.gone(sender),
            // A refresh that fails, or a row of another article, changes nothing:
            // what is on screen is true.
            _ => {}
        }
    }

    /// The core's row of the open article, as it is now: the line under the
    /// title follows, the text and the place stay, and a place that another
    /// device got to is for [`Phone`] to judge (`article::Reading::kept`).
    fn on_row(&mut self, row: Row, sender: &ComponentSender<Self>) {
        let title_changed = self
            .row
            .as_ref()
            .is_none_or(|old| old.item.title != row.item.title);
        self.row = Some(row);
        if title_changed {
            self.titled(sender);
        }
        if matches!(self.content, Content::Article(_)) {
            self.read_kept(sender, article::Why::Changed);
        }
    }
}

impl Reader {
    /// What a message does to the page.
    fn handle(&mut self, message: Input, sender: &ComponentSender<Self>) {
        let sender = sender.clone();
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
            Input::Action(_) | Input::Said => {}
            Input::Actions(message) => self.actions.emit(message),
            Input::More(message) => self.more.emit(message),
            Input::View(output) => self.on_view(output, &sender),
            Input::Page(ticket, answer) => {
                if let Some(opening) = self.opening.as_mut().filter(|o| o.ticket == ticket) {
                    opening.page = Some(*answer);
                    self.advance(&sender);
                }
            }
            Input::PageAgain(opening, answer) => self.page_again(opening, *answer),
            Input::Stored(ticket, answer) => {
                if let Some(opening) = self.opening.as_mut().filter(|o| o.ticket == ticket) {
                    opening.stored = Some(*answer);
                    self.advance(&sender);
                }
            }
            Input::Styled(ticket, asked) => self.styled(ticket, *asked, &sender),
            Input::Restyle => self.restyle(&sender),
            Input::Saved(saved) => self.saved(saved, &sender),
            Input::Kept(opening, why, stored) => self.kept(opening, why, *stored, &sender),
            Input::Tick(opening) => self.tick(opening, &sender),
            Input::Active(active) => self.active(active, &sender),
            Input::Row(ticket, answer) => {
                if let Some(opening) = self.opening.as_mut().filter(|o| o.ticket == ticket) {
                    opening.row = Some(*answer);
                    self.advance(&sender);
                }
            }
            Input::Text(ticket, answer) => {
                if let Some(opening) = self.opening.as_mut().filter(|o| o.ticket == ticket) {
                    opening.text = Some(*answer);
                    self.advance(&sender);
                }
            }
            Input::Waited(ticket) => {
                if let Some(opening) = self.opening.as_mut().filter(|o| o.ticket == ticket) {
                    opening.waited = true;
                    self.advance(&sender);
                }
            }
            Input::Core(event) => self.on_event(&event, &sender),
            Input::Refreshed(ticket, item, answer) => {
                self.refreshed(ticket, item, *answer, &sender);
            }
            Input::GoThere => {
                if let Some(place) = self.phone.offered() {
                    self.banner = None;
                    self.go_to(place);
                }
            }
            Input::Dismiss => {
                self.phone.dismiss();
                self.banner = None;
            }
            Input::DownloadAgain => self.download_again(&sender),
            Input::Redownloaded(item, answer) => self.redownloaded(item, answer, &sender),
            Input::TryAgain => self.reopen(&sender),
            Input::ListEmpty(empty) => self.list_is_empty = empty,
            Input::Announce(ticket, item) => self.announced(ticket, item),
        }
    }
}

#[cfg(test)]
mod pictures;
#[cfg(test)]
mod state_tests;
#[cfg(test)]
mod tests;
