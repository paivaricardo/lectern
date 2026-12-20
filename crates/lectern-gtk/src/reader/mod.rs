// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The article page (TAR-076): the reader's pane, with its header (the item's
//! actions, the title and the time left), the quiet empty state, the states
//! without text, the head of the article inside its sheet and, below it, the
//! text that the bridge draws. In a narrow window the item's actions are in a
//! bar at the bottom.
//!
//! Stage 4 replaces the bridge with the definitive reader; this pane, its
//! header and its messages stay.
//!
//! - [`head`]: the site, the title and the byline, which scroll with the text.
//! - [`sheet`]: where the head goes, in the bridge's scrolled area, and what
//!   that costs (the bridge counts it as text).
//! - [`place`]: the sums that give the head back, so that the place that goes
//!   to the core and to Instapaper is the text's.
//! - [`phone`]: what to do when another device reads further.
//! - [`line`]: the words under the title.
//! - [`states`]: the pages that have no article to draw.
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
//! The bridge says where the person is, and the reader writes it to the core.
//! A failure to write interrupts nothing: it is a line in the log, with no
//! title in it, and the next write tries again. The core's own change events
//! tell what another device did; see [`phone`].

mod head;
mod line;
mod phone;
mod place;
mod sheet;
mod states;

use std::cell::Cell;
use std::time::Duration;

use gettextrs::gettext;
use lectern_core::facade::events::{Articles, Came};
use lectern_core::facade::input::Fraction;
use lectern_core::facade::row::{ArticleText, Row};
use lectern_core::facade::state::Network;
use lectern_core::facade::{Event, FacadeError};
use lectern_core::library::types::Content as Text;
use lectern_core::library::LibraryError;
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
use crate::core::{ask, listen, words};
use crate::status::announce;

use phone::{Phone, Verdict};
use sheet::Sheet;
use states::{Press, States};

/// How long opening an article may take before the page says that it is
/// downloading.
const PATIENCE: Duration = Duration::from_millis(300);

/// How long an article is on the page, with the keyboard in the page, before the
/// screen reader is told its title: J and K through ten articles name the last.
const ANNOUNCE_AFTER: Duration = Duration::from_millis(700);

/// How many articles' sheets are remembered.
const SHEETS_KEPT: usize = 8;

thread_local! {
    static WAIT: Cell<Duration> = const { Cell::new(PATIENCE) };
    static ANNOUNCE: Cell<Duration> = const { Cell::new(ANNOUNCE_AFTER) };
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
    /// The article that the bridge holds (and the head is for).
    shown: Option<ItemId>,
    /// The sizes of the sheet of the last articles that left, newest last. The
    /// bridge says the position of an article as it goes, and the sheet is
    /// another one by the time the reader hears it.
    sheets: Vec<(ItemId, place::Sheet)>,
    phone: Phone,
    /// The place that the band on top of the text offers.
    banner: Option<f64>,
    /// The positions that could not be written, to try again: the last one of
    /// each article. A deleted article refuses the place it was left at, and
    /// Undo brings it back.
    unsaved: Vec<Saved>,
    /// The positions that the core is writing now.
    writing: Vec<Saved>,
    /// The serial of the last write sent, and of the last that the core
    /// acknowledged for each of the last articles.
    sent: u64,
    acknowledged: Vec<(ItemId, u64)>,
    /// The announcement of the article on the page: one that is replaced before
    /// it is due (J, J, J) is never made.
    heard: Latest,
    /// What that announcement says.
    words: String,
    sheet: Option<Sheet>,
    /// The body of the page, which keeps the keyboard while one page changes
    /// for another.
    body: gtk::Overlay,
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

/// The two answers that opening asks for, as they come.
struct Opening {
    ticket: Ticket,
    row: Option<Result<Row, FacadeError>>,
    text: Option<Result<ArticleText, FacadeError>>,
    /// The patience ran out: the page says that it is downloading.
    waited: bool,
    /// The place that this window wrote for the article, when the core may have
    /// answered the row before it.
    written: Option<f64>,
}

/// A position that was written, or that was to be.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Saved {
    item: ItemId,
    place: Fraction,
    seen: Fraction,
    /// The order in which the writes were sent: their answers come in any
    /// order, and a failure of an old one is no reason to write it again over a
    /// newer one.
    serial: u64,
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
    /// The person did something to the article: scrolled, pressed a key,
    /// clicked.
    Touched,
    /// The text moved.
    Scrolled,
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
    /// The core's answer to a position that was written.
    Recorded(Saved, Result<(), FacadeError>),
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

/// What the tests of the window ask of the page.
#[cfg(test)]
impl Reader {
    /// The article that the bridge holds.
    pub(crate) fn shown(&self) -> Option<ItemId> {
        self.shown
    }

    /// Where the view is, as a share of the text.
    pub(crate) fn place(&self) -> Option<f64> {
        self.sheet.as_ref().and_then(Sheet::place)
    }

    /// Whether the person has touched the article since it opened.
    pub(crate) fn touched(&self) -> bool {
        self.phone.is_touched()
    }

    /// The scrolled area of the text.
    pub(crate) fn scroller(&self) -> gtk::ScrolledWindow {
        self.bridge.widget().clone()
    }

    /// Whether the item buttons are on show.
    pub(crate) fn buttons_show(&self) -> bool {
        self.actions.widget().is_visible()
    }

    /// The person scrolls to the share `fraction` of the text.
    pub(crate) fn read_to(&self, fraction: f64) {
        let Some(sheet) = self.sheet.as_ref().and_then(Sheet::measure) else {
            return;
        };
        let adjustment = self.scroller().vadjustment();
        let end = adjustment.upper() - adjustment.page_size();
        adjustment.set_value((sheet.in_sheet(fraction) * sheet.upper).min(end));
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
        let bridge = Bridge::builder()
            .launch(bridge::Init {
                services: init.services.clone(),
            })
            .forward(sender.input_sender(), Input::Bridge);
        let scroller = bridge.widget().clone();
        let sheet = Sheet::around(&scroller);
        watch_the_person(&scroller, &sender);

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
        body.add_overlay(bridge.widget());
        root.add_top_bar(&header);
        root.add_top_bar(&banner);
        root.set_content(Some(&body));
        root.add_bottom_bar(&bottom);
        root.set_reveal_bottom_bars(false);

        let online = init.services.core.status().network == Network::Online;
        let model = Self {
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
            sheets: Vec::new(),
            phone: Phone::default(),
            banner: None,
            unsaved: Vec::new(),
            writing: Vec::new(),
            sent: 0,
            acknowledged: Vec::new(),
            heard: Latest::default(),
            words: String::new(),
            sheet,
            body,
            actions,
            more,
            bridge,
        };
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
        if std::mem::discriminant(&self.content) != page {
            park(&self.body);
        }
    }

    fn update_view(&self, widgets: &mut Self::Widgets, _sender: ComponentSender<Self>) {
        widgets.title.set_title(&self.title());
        widgets.title.set_subtitle(&self.subtitle());
        widgets
            .states
            .show(&self.content, self.area, self.list_is_empty);
        widgets
            .states
            .page
            .set_visible(!matches!(self.content, Content::Article(_)));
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
            home.append(actions);
        }
        actions.set_homogeneous(narrow);
        actions.set_hexpand(narrow);
        actions.set_visible(open);
        self.more.widget().set_visible(open);
        widgets.root.set_reveal_bottom_bars(narrow && open);
    }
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
fn park(body: &gtk::Overlay) {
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
    hand_over(body, HAND_OVER_TRIES);
}

/// How many times, a fiftieth of a second apart, the new page is looked for
/// before the keyboard is left on the body: a page that takes five seconds to
/// appear has bigger problems.
const HAND_OVER_TRIES: u32 = 250;

/// Gives the keyboard, from the body, to the scrolled area that is on screen.
fn hand_over(body: &gtk::Overlay, tries: u32) {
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
        match scroller_of(body.upcast_ref()) {
            Some(scroller) if scroller.grab_focus() => body.set_focusable(false),
            _ if tries > 0 => {
                let body = body.clone();
                gtk::glib::timeout_add_local_once(Duration::from_millis(20), move || {
                    hand_over(&body, tries - 1);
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

/// Tells the reader that the person touches the article: the wheel, the touch,
/// a click or a key that moves through the text. What the reader itself does
/// to the view is not this, and nothing here claims the event.
fn watch_the_person(scroller: &gtk::ScrolledWindow, sender: &ComponentSender<Reader>) {
    let scroll = gtk::EventControllerScroll::new(
        gtk::EventControllerScrollFlags::BOTH_AXES | gtk::EventControllerScrollFlags::KINETIC,
    );
    scroll.set_propagation_phase(gtk::PropagationPhase::Capture);
    scroll.connect_scroll({
        let input = sender.input_sender().clone();
        move |_, _, _| {
            let _ = input.send(Input::Touched);
            gtk::glib::Propagation::Proceed
        }
    });
    scroller.add_controller(scroll);

    let press = gtk::GestureClick::new();
    press.set_button(0);
    press.set_propagation_phase(gtk::PropagationPhase::Capture);
    press.connect_pressed({
        let input = sender.input_sender().clone();
        move |_, _, _, _| {
            let _ = input.send(Input::Touched);
        }
    });
    scroller.add_controller(press);

    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    keys.connect_key_pressed({
        let input = sender.input_sender().clone();
        move |_, key, _, _| {
            use gtk::gdk::Key;
            if matches!(
                key,
                Key::Up
                    | Key::Down
                    | Key::Page_Up
                    | Key::Page_Down
                    | Key::Home
                    | Key::End
                    | Key::space
                    | Key::KP_Up
                    | Key::KP_Down
                    | Key::KP_Page_Up
                    | Key::KP_Page_Down
                    // From link to link: the view follows.
                    | Key::Tab
                    | Key::ISO_Left_Tab
            ) {
                let _ = input.send(Input::Touched);
            }
            gtk::glib::Propagation::Proceed
        }
    });
    scroller.add_controller(keys);

    scroller.vadjustment().connect_value_changed({
        let input = sender.input_sender().clone();
        move |_| {
            let _ = input.send(Input::Scrolled);
        }
    });
}

impl Reader {
    // --- What the header says ---

    fn title(&self) -> String {
        match (&self.item, &self.row) {
            (Some(_), Some(row)) => words::title_of(&row.item),
            _ => gettext("Lectern"),
        }
    }

    fn subtitle(&self) -> String {
        match (&self.item, &self.row) {
            (Some(_), Some(row)) => line::under_the_title(row),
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
            written: self
                .writing
                .iter()
                .rev()
                .chain(&self.unsaved)
                .find(|saved| saved.item == open.id)
                .map(|saved| saved.place.get()),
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
            if let Some(Opening {
                row: Some(row),
                text: Some(text),
                written,
                ..
            }) = self.opening.take()
            {
                self.arrived(row, text, written, sender);
            }
            return;
        }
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
        written: Option<f64>,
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
            Ok(ArticleText::Ready(text)) => self.present(row, text, written, sender),
            Ok(ArticleText::NotDownloaded) => self.settle(Content::NotDownloaded, Some(row)),
            Ok(ArticleText::Unavailable) => self.settle(Content::Unavailable, Some(row)),
            Ok(ArticleText::Damaged) => self.settle(Content::Damaged, Some(row)),
            Err(error) => self.settle(Content::Failed(words::sentence(&error)), Some(row)),
        }
        self.titled(sender);
    }

    /// Shows the article: its head, and its text from the place it was left at,
    /// which is the one that this window wrote if the row is older than it.
    fn present(
        &mut self,
        row: Row,
        text: Box<Text>,
        written: Option<f64>,
        sender: &ComponentSender<Self>,
    ) {
        let Some(open) = self.item else {
            return;
        };
        self.retire();
        let place = written.or(row.item.progress.map(|progress| progress.percentage));
        self.banner = None;
        self.phone = Phone::opened_at(place.unwrap_or(0.0));
        if let Some(sheet) = &self.sheet {
            sheet.set_head(Some(&head::build(&row, &text)));
            sheet.set_tail(text.paywalled.then(|| head::paywalled(&row)).as_ref());
        }
        self.shown = Some(open.id);
        self.bridge.emit(bridge::Input::Show {
            item: open.id,
            document: text.clone(),
            place,
        });
        // The keyboard rests on the scrolled area: what it is called is the
        // article, and not "scroll pane".
        self.bridge
            .widget()
            .update_property(&[gtk::accessible::Property::Label(&words::title_of(
                &row.item,
            ))]);
        self.announce_soon(open.id, &row, sender);
        self.row = Some(row);
        self.content = Content::Article(text);
        // The place that the page shows and the core does not have (an article
        // that was deleted, and Undo brought back) is written now: the person
        // may read no more of it.
        if let Some(at) = self.unsaved.iter().position(|old| old.item == open.id) {
            let old = self.unsaved.remove(at);
            self.write(old, sender);
        }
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
        gtk::glib::timeout_add_local_once(ANNOUNCE.with(Cell::get), move || {
            let _ = input.send(Input::Announce(ticket, item));
        });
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

    /// A page with no article to draw: what the bridge held is let go, and its
    /// position, if the person had one, is said first.
    fn settle(&mut self, content: Content, row: Option<Row>) {
        self.retire();
        self.heard.cancel();
        self.banner = None;
        self.phone = Phone::default();
        self.bridge.emit(bridge::Input::Clear);
        self.shown = None;
        if let Some(sheet) = &self.sheet {
            sheet.set_head(None);
            sheet.set_tail(None);
        }
        self.content = content;
        self.row = row;
    }

    /// The sizes of the sheet that is about to go, for the position that the
    /// bridge says as it goes.
    fn retire(&mut self) {
        let Some((item, sheet)) = self.shown.zip(self.sheet.as_ref().and_then(Sheet::measure))
        else {
            return;
        };
        self.sheets.retain(|(known, _)| *known != item);
        self.sheets.push((item, sheet));
        if self.sheets.len() > SHEETS_KEPT {
            self.sheets.remove(0);
        }
    }

    /// The sheet that this article had when it was last on screen.
    fn known(&self, item: ItemId) -> Option<place::Sheet> {
        self.sheets
            .iter()
            .find(|(known, _)| *known == item)
            .map(|(_, sheet)| *sheet)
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

    /// The core's row of the open article, as it is now: the head and the line
    /// under the title follow, the text and the place stay, and a place that
    /// another device got to is for [`Phone`] to judge.
    fn on_row(&mut self, row: Row, sender: &ComponentSender<Self>) {
        let place = row.item.progress.map(|progress| progress.percentage);
        let head_changed = self
            .row
            .as_ref()
            .is_none_or(|old| head_key(old) != head_key(&row));
        let title_changed = self
            .row
            .as_ref()
            .is_none_or(|old| old.item.title != row.item.title);
        if let (Content::Article(text), true, Some(sheet)) =
            (&self.content, head_changed, &self.sheet)
        {
            sheet.set_head(Some(&head::build(&row, text)));
        }
        self.row = Some(row);
        if title_changed {
            self.titled(sender);
        }
        if let (Some(place), Content::Article(_)) = (place, &self.content) {
            let now = self.sheet.as_ref().and_then(Sheet::place);
            match self.phone.heard(place, now) {
                Verdict::Nothing => {}
                Verdict::Go(place) => self.go_to(place),
                Verdict::Offer(place) => self.banner = Some(place),
            }
        }
    }

    // --- Where the person is ---

    /// The text moved: a band that offers a place that the person has now
    /// reached has nothing left to offer.
    fn scrolled(&mut self) {
        if self.banner.is_none() {
            return;
        }
        if let Some(now) = self.sheet.as_ref().and_then(Sheet::place) {
            if self.phone.passed(now) {
                self.banner = None;
            }
        }
    }

    /// Takes the view to `place`, a share of the text.
    fn go_to(&mut self, place: f64) {
        self.bridge.emit(bridge::Input::Go(place));
        self.phone.went_to(place);
    }

    // --- Progress ---

    /// The bridge says where the person is, as shares of the sheet: they go to
    /// the core as shares of the text.
    fn record(&mut self, item: ItemId, place: f64, seen: f64, sender: &ComponentSender<Self>) {
        let measured = if self.shown == Some(item) {
            self.sheet.as_ref().and_then(Sheet::measure)
        } else {
            self.known(item)
        };
        if measured.is_none() && self.shown != Some(item) && !(place >= 1.0 && seen >= 1.0) {
            // An article that left and whose sheet nobody measured: its numbers
            // are shares of a sheet that is gone, and read by another one they
            // would be a place that it never had.
            return;
        }
        let (place, seen) = place::in_text(measured, place, seen);
        let (Some(place), Some(seen)) = (Fraction::new(place), Fraction::new(seen)) else {
            return;
        };
        if self.shown == Some(item) {
            self.phone.wrote(place.get());
        }
        if let Some(opening) = self
            .opening
            .as_mut()
            .filter(|_| self.item.is_some_and(|open| open.id == item))
        {
            // Its row may have been read before this is written.
            opening.written = Some(place.get());
        }
        // What could not be written before goes first, if it was for another
        // article: for this one, what is written now says more.
        for old in std::mem::take(&mut self.unsaved) {
            if old.item != item {
                self.write(old, sender);
            }
        }
        self.sent += 1;
        let serial = self.sent;
        self.write(
            Saved {
                item,
                place,
                seen,
                serial,
            },
            sender,
        );
    }

    fn write(&mut self, saved: Saved, sender: &ComponentSender<Self>) {
        self.writing.push(saved);
        let task = self
            .services
            .core
            .record_progress(saved.item, saved.place, saved.seen);
        ask(sender, async move { Input::Recorded(saved, task.await) });
    }

    /// Progress is kept for later: a failure is no toast and no pause for the
    /// person, only a line in the log (with no title in it) and the next try.
    fn recorded(&mut self, saved: Saved, answer: Result<(), FacadeError>) {
        if let Some(at) = self.writing.iter().position(|writing| *writing == saved) {
            self.writing.remove(at);
        }
        // A newer write of the same article, answered or still on its way, says
        // more than this one, whatever this one's answer is.
        let superseded = self
            .writing
            .iter()
            .any(|other| other.item == saved.item && other.serial > saved.serial)
            || self
                .acknowledged
                .iter()
                .any(|(item, serial)| *item == saved.item && *serial > saved.serial)
            || self
                .unsaved
                .iter()
                .any(|old| old.item == saved.item && old.serial > saved.serial);
        match answer {
            // What failed before stays to be tried: this write was of another
            // article, or it is the retry of what `record` took out of `unsaved`.
            Ok(()) => {
                if !superseded {
                    self.acknowledged.retain(|(item, _)| *item != saved.item);
                    self.acknowledged.push((saved.item, saved.serial));
                    if self.acknowledged.len() > SHEETS_KEPT {
                        self.acknowledged.remove(0);
                    }
                }
            }
            Err(_) if superseded => {}
            Err(error) => {
                tracing::warn!(
                    ?error,
                    "could not save the reading progress; it will be tried again"
                );
                self.unsaved.retain(|old| old.item != saved.item);
                self.unsaved.push(saved);
                if self.unsaved.len() > SHEETS_KEPT {
                    self.unsaved.remove(0);
                }
            }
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
            Input::Action(_) => {}
            Input::Actions(message) => self.actions.emit(message),
            Input::More(message) => self.more.emit(message),
            Input::Bridge(bridge::Output::Position { item, place, seen }) => {
                self.record(item, place, seen, &sender);
            }
            Input::Bridge(bridge::Output::Link(address)) => {
                let _ = sender.output(Output::Link(address));
            }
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
            Input::Touched => self.phone.touch(),
            Input::Scrolled => self.scrolled(),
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
            Input::Recorded(saved, answer) => self.recorded(saved, answer),
            Input::ListEmpty(empty) => self.list_is_empty = empty,
            Input::Announce(ticket, item) => self.announced(ticket, item),
        }
    }
}

/// What of an article the head and the line under the title show: a change of
/// the place or of what was seen is not one of them.
fn head_key(row: &Row) -> impl PartialEq + '_ {
    (
        &row.item.title,
        &row.item.description,
        &row.item.author,
        &row.item.domain,
        &row.item.url,
        &row.tags,
        row.text,
    )
}

#[cfg(test)]
mod pictures;
#[cfg(test)]
mod tests;
