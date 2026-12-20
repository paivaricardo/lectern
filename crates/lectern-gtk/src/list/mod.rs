// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The article list (TAR-067): one section of To Read at a time, fast with
//! thousands of rows, with its header (Toggle Sidebar, Search, Save an
//! Article…, Main Menu), the search bar (TAR-068) and the empty states.

pub(crate) mod day;
mod empty;
mod finding;
mod meta;
mod place;
pub mod progress;
mod row;
mod rows;
pub mod search;
mod thumbs;

#[cfg(test)]
mod tests;

use gettextrs::{gettext, ngettext};
use lectern_core::facade::events::Came;
use lectern_core::facade::list::Position;
use lectern_core::facade::row::{Page, Row, Sidebar};
use lectern_core::facade::state::Account;
use lectern_core::facade::{Event, FacadeError};
use lectern_core::library::LibraryError;
use relm4::gtk::glib;
use relm4::{
    adw, gtk, Component, ComponentController, ComponentParts, ComponentSender, Controller,
    SimpleComponent,
};

use adw::prelude::*;

use crate::actions::catalog::Id;
use crate::contract::{Area, ItemId, Layout, OpenItem, Services, View};
use crate::core::latest::{Latest, Ticket};
use crate::core::listing::{Ask, Listing, Outcome};
use crate::core::rows::{Change, Question};
use crate::core::{ask, listen, words};
use crate::save::{self, Save};
use crate::sections::{coming, view_name};
use crate::status::offline::{self, Offline};
use crate::status::wake::Wake;
use crate::window::main_menu;

use empty::{Empty, Facts};
use finding::Finding;
use row::Context;
use rows::{Callbacks, Rows};
use search::SearchBar;

/// How many rows one page has.
const PAGE: u32 = 50;

/// How soon the count of the header may be asked again, at most.
const COUNTS_EVERY: std::time::Duration = std::time::Duration::from_secs(1);

/// Who moved the selection: the person (a click, J, K) or the list itself (an
/// article left, the core changed the rows).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Chooser {
    Person,
    List,
}

/// The list pane.
pub struct List {
    view: View,
    /// The name of the section, for the title of the header.
    name: String,
    area: Area,
    layout: Layout,
    services: Services,
    save: Controller<Save>,
    search: Controller<SearchBar>,
    /// What the search found, on a page of its own (`finding.rs`).
    finding: Finding,
    /// The Search button of the header: it and the bar say the same.
    search_button: gtk::ToggleButton,
    offline: Controller<Offline>,
    main_menu: gtk::MenuButton,
    /// The rows, the empty state, or the page of an area that has no list yet.
    pages: gtk::Stack,
    coming: adw::Bin,
    empty_page: adw::Bin,
    banner: adw::Banner,
    rows: Rows,
    /// What the section holds, kept true (`core::listing`).
    listing: Listing,
    /// The article that was selected, as the person was told.
    reported: Option<ItemId>,
    /// Who made the last choice that was told.
    chooser: Chooser,
    /// What the person was told of it: its place in the section may change,
    /// its buttons too.
    open: Option<OpenItem>,
    /// What the list is going to do as soon as the rows allow. The list's own
    /// moves (`Rows::take_by_itself`) leave it as it is; the person's choice
    /// and Up take it away.
    wanted: Option<Wanted>,
    /// The last article that came from outside (an undo, a result, a toast):
    /// if older news says that it left, the core is asked and it is chosen
    /// again when it is here. The person's own choice, Up or Enter, ends it.
    brought_back: Option<ItemId>,
    /// The question about an article that comes from outside.
    looking: Latest,
    counts: Counting,
    facts: Option<Facts>,
    /// The first rows of this section came.
    loaded: bool,
    /// The sentence of the last failed reload, until a reload works.
    failure: Option<String>,
    connected: bool,
    shown_empty: Option<Empty>,
    /// What `Output::Empty` said last, if it said anything.
    told_empty: Option<bool>,
    /// A page failed: none is asked for by itself until Try Again, a load that
    /// works or a key of the person (End, J). It never outlives the line that
    /// offers Try Again (`failure`).
    stopped: bool,
    /// The one timer of the pane: the minute that turns, so that "Today"
    /// becomes "Yesterday" with the calendar, also after the machine slept
    /// (the timer does not run while it sleeps; the window becoming the one in
    /// use refreshes the dates too).
    wake: Wake,
    /// `Input::Focus` came and the keyboard has not been given yet: where the
    /// keyboard was when it came.
    focus_wanted: Option<Keyboard>,
    /// Toggle Sidebar (the wide and medium arrangements) and Back (the narrow
    /// one), at the start of the header.
    toggle_sidebar: gtk::ToggleButton,
    back: gtk::Button,
}

/// Where the keyboard was when `Input::Focus` came.
#[derive(Debug)]
struct Keyboard(Option<gtk::Widget>);

/// What the list waits for before it selects.
#[derive(Debug, Clone, PartialEq)]
enum Wanted {
    /// This article, which is not among the rows yet. `checked` is what the
    /// core said of it: where it falls in the order, when it belongs here.
    ///
    /// `back` says that the article was here and left, and that the core must
    /// say that it is coming back: an article that is gone is not waited for.
    Item {
        item: ItemId,
        checked: Option<Position>,
    },
    /// The row after this one, which a page has still to bring (J on the last
    /// row that is held).
    After(ItemId),
    /// The last article of the section (End): every page has to come first.
    Last,
}

/// The question about the counts, one at a time.
#[derive(Debug, Default)]
struct Counting {
    latest: Latest,
    asking: bool,
    again: bool,
}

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
    Show {
        view: View,
        name: String,
    },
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
    /// The pane of the sections is on show or not: the toggle in the header
    /// says so.
    SidebarShown(bool),
    /// An action of this screen's was fired: Next and Previous Item, Search,
    /// Main Menu.
    Action(Id),
    /// An action of the save screen's, passed through: it lives in the
    /// header of this pane.
    Save(save::Input),
    /// An article left this section: select the next one.
    Left(ItemId),
    /// A key of the open article, on its way: it comes back as
    /// `Output::Relayed`, after the choices that were made before it. J and
    /// Delete that arrive together (the window was busy) are in the window's
    /// queue before the list has heard J: without this, Delete would fall on
    /// the article that the person just left.
    Relay(Id),
    /// What the search bar says, forwarded by the list's own bar.
    Query(String),
    /// The search bar opened or closed.
    SearchOpen(bool),
    /// Put the cursor in the search with its last text (Ctrl+F on a search
    /// that was closed with a text still in it, or the person coming back
    /// from an undo).
    ReopenSearch,
    /// Open the search with this text in it, and choose this article among the
    /// results: an undo that returns to a search (TAR-068, TAR-069).
    Search {
        text: String,
        item: Option<ItemId>,
    },
    // What follows is this screen's own wiring: nobody outside sends it.
    /// What the results of a search say (`finding.rs`).
    Finding(finding::Message),
    /// What the core says.
    Core(Event),
    /// The answers of the core, with the ticket they were asked with.
    Reloaded(Ticket, Result<Page, FacadeError>),
    Paged(Ticket, Result<Page, FacadeError>),
    Rows(Question, Result<Vec<Row>, FacadeError>),
    /// The answer about an article that was chosen from outside.
    Found(Ticket, ItemId, Box<Result<Row, FacadeError>>),
    /// The counts of the library, for the header and the empty states.
    Counts(Ticket, Result<Sidebar, FacadeError>),
    /// The time to ask the counts again has come.
    CountsAgain,
    /// The person came near the last row that is held.
    More,
    /// The selection of the view changed, by the person or by the list.
    Chosen,
    /// An article is being dragged, or the drag ended (`None`).
    Dragging(Option<ItemId>),
    /// Enter, or a click or a tap on the row at this position.
    Activate(u32),
    /// End: the last article.
    End,
    /// A key that goes up: what was wanted down the list is given up.
    GiveUp,
    /// Try Again, on the line of a failed load.
    Retry,
    /// The calendar turned to another day.
    NewDay,
    /// The timer of the minute fired (`Wake`); its number says which one.
    Woke(u64),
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
    /// A key of the open article, after what was chosen before it
    /// (`Input::Relay`).
    Relayed(Id),
    /// An article is being dragged (the sidebar dims the folders that cannot
    /// take it), or the drag ended or was cancelled: `None`, always.
    Dragging(Option<ItemId>),
    /// There is nothing to choose from any more, or there is again: the quiet
    /// page of the reader then says less, or more.
    Empty(bool),
}

impl List {
    /// Whether the choice told last was the person's: the keys that waited for
    /// the article that left must not fall on one that was clicked (TAR-069).
    pub(crate) fn chosen_by_the_person(&self) -> bool {
        self.chooser == Chooser::Person
    }

    /// The article that stayed open after its search and is not of the section:
    /// an action does not take it out of the list (TAR-068, TAR-069).
    pub(crate) fn open_apart(&self) -> Option<ItemId> {
        self.finding.guest.as_ref().map(|guest| guest.open.id)
    }
}

#[cfg(test)]
impl List {
    /// The article that is selected, or that the list is about to select, for
    /// the tests of the window.
    pub(crate) fn selected(&self) -> Option<ItemId> {
        match self.wanted {
            Some(Wanted::Item { item, .. }) => Some(item),
            _ => self.reported,
        }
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
                // Back is the button of the catalog (name, tooltip and key),
                // not a second one that the navigation view adds.
                set_show_back_button: false,
                pack_start: &model.toggle_sidebar,
                pack_start: &model.back,
                #[wrap(Some)]
                set_title_widget = &adw::WindowTitle {
                    #[watch]
                    set_title: &model.title(),
                    #[watch]
                    set_subtitle: &model.subtitle(),
                },
                pack_end: &model.main_menu,
                pack_end: model.save.widget(),
                pack_end: &model.search_button,
            },
            add_top_bar: model.search.widget(),
            // The offline banner is TAR-074's; its place is here.
            add_top_bar: model.offline.widget(),

            set_content: Some(&model.pages),
        }
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one widget after the other, in the order they are on the screen"
    )]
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
        let search = finding::search_bar(&sender);
        let offline = Offline::builder()
            .launch(offline::Init {
                services: init.services.clone(),
            })
            .detach();

        // The core is heard from the first moment: its first event is
        // `Reload`, which loads the first rows (see `example/`).
        listen(&init.services.core, &sender, Input::Core);

        let context = Context::new(init.services.core.clone(), init.view);
        let connected = is_connected(&init.services.core.status().account);
        context.connected.set(connected);
        let wiring = |input: fn() -> Input| {
            let sender = sender.input_sender().clone();
            Box::new(move || {
                // The view outlives the screen by a moment: nobody is left to
                // tell then.
                let _ = sender.send(input());
            }) as Box<dyn Fn()>
        };
        let rows = Rows::new(
            context,
            Callbacks {
                chosen: wiring(|| Input::Chosen),
                activated: {
                    let sender = sender.input_sender().clone();
                    Box::new(move |position| {
                        let _ = sender.send(Input::Activate(position));
                    })
                },
                end: wiring(|| Input::End),
                up: wiring(|| Input::GiveUp),
                active: wiring(|| Input::NewDay),
                near_end: wiring(|| Input::More),
                dragging: {
                    let sender = sender.input_sender().clone();
                    Box::new(move |item| {
                        let _ = sender.send(Input::Dragging(item));
                    })
                },
            },
        );

        let banner = adw::Banner::builder()
            .button_label(gettext("Try Again"))
            .build();
        banner.connect_button_clicked({
            let sender = sender.input_sender().clone();
            move |_| {
                let _ = sender.send(Input::Retry);
            }
        });
        let pages = gtk::Stack::builder().vexpand(true).build();
        let list_page = gtk::Box::new(gtk::Orientation::Vertical, 0);
        list_page.append(&banner);
        list_page.append(&rows.scroll);
        let coming = adw::Bin::new();
        let empty_page = adw::Bin::new();
        let finding = Finding::new(rows.context(), &sender);
        pages.add_named(&list_page, Some(ROWS));
        pages.add_named(&empty_page, Some(EMPTY));
        pages.add_named(&coming, Some(COMING));
        pages.add_named(&finding.page, Some(RESULTS));
        let search_button = search_button(&search);

        let model = Self {
            view: init.view,
            name: view_name(init.view),
            area: init.area,
            layout: Layout::Split,
            services: init.services,
            save,
            search,
            finding,
            search_button,
            offline,
            main_menu: main_menu::button(),
            pages,
            coming,
            empty_page,
            banner,
            rows,
            listing: Listing::new(init.view, PAGE),
            reported: None,
            chooser: Chooser::List,
            open: None,
            wanted: None,
            brought_back: None,
            looking: Latest::default(),
            counts: Counting::default(),
            facts: None,
            loaded: false,
            failure: None,
            connected,
            shown_empty: None,
            told_empty: None,
            stopped: false,
            focus_wanted: None,
            wake: Wake::default(),
            toggle_sidebar: toggle_button(Id::ToggleSidebar),
            back: header_button(Id::Back),
        };
        let widgets = view_output!();
        let mut model = model;
        model.rows.set_label(&model.name);
        model.tell_scope();
        model.arrange_header();
        model.sync_pages(&sender);
        ComponentParts { model, widgets }
    }

    #[expect(clippy::too_many_lines, reason = "one arm for each message")]
    fn update(&mut self, message: Self::Input, sender: ComponentSender<Self>) {
        // The view chooses at once and its word (`Input::Chosen`) waits behind
        // the messages that were already there. It is heard before any of
        // them: what the core says of the list would take the choice back. Only
        // a key does not: J pressed twice is told as one choice, the last.
        if !matches!(message, Input::Action(_)) {
            self.hear_choices(&sender);
        }
        match message {
            Input::Show { view, name } => self.show(view, name, &sender),
            Input::Name(name) => self.rename(name),
            Input::Area(area) => {
                self.area = area;
                self.close_search(&sender, true);
            }
            Input::Select(item) => self.select_from_outside(item, &sender),
            Input::SidebarShown(shown) => self.toggle_sidebar.set_active(shown),
            Input::Layout(layout) => {
                self.layout = layout;
                self.rows.set_narrow(layout == Layout::Pages);
                self.finding.set_narrow(layout == Layout::Pages);
                self.arrange_header();
            }
            Input::Action(Id::Search)
            | Input::Query(_)
            | Input::SearchOpen(_)
            | Input::Finding(_)
            | Input::ReopenSearch
            | Input::Search { .. } => self.on_search(message, &sender),
            Input::Action(Id::MainMenu) => main_menu::open_from_the_keyboard(&self.main_menu),
            Input::Action(Id::NextItem) => self.step(1, &sender),
            Input::Action(Id::PreviousItem) => self.step(-1, &sender),
            // `Chosen` was heard above.
            Input::Action(_) | Input::Chosen => {}
            Input::Dragging(item) => {
                let _ = sender.output(Output::Dragging(item));
            }
            Input::Focus => self.focus_wanted = Some(Keyboard(self.rows.keyboard())),
            Input::Save(message) => self.save.emit(message),
            Input::Left(item) => self.left(item, &sender),
            // The choice was told above.
            Input::Relay(id) => sender.output(Output::Relayed(id)).unwrap_or(()),

            // The core, and its answers.
            Input::Core(event) => self.on_core(&event, &sender),
            Input::Reloaded(ticket, answer) => {
                let outcome = self.listing.reloaded(ticket, answer);
                if outcome.error.is_none() && !self.listing.is_loading() {
                    self.loaded = true;
                    self.failure = None;
                    self.stopped = false;
                }
                self.apply(outcome, &sender);
            }
            Input::Paged(ticket, answer) => {
                let outcome = self.listing.paged(ticket, answer);
                if outcome.error.is_none() {
                    self.failure = None;
                    self.stopped = false;
                }
                self.apply(outcome, &sender);
            }
            Input::Rows(question, answer) => {
                let outcome = self.listing.rows_answered(&question, answer);
                self.apply(outcome, &sender);
            }
            Input::Found(ticket, item, answer) => self.found(ticket, item, *answer, &sender),
            Input::Counts(ticket, answer) => self.counted(ticket, answer, &sender),
            Input::CountsAgain => {
                self.counts.asking = false;
                self.ask_counts(&sender);
            }
            Input::More => {
                // After a page failed, no page is asked for by itself: the
                // person says when (Try Again, or End).
                if !self.stopped {
                    if let Some(question) = self.listing.more() {
                        self.run(question, &sender);
                    }
                }
            }
            Input::Activate(position) => {
                let row = usize::try_from(position)
                    .ok()
                    .and_then(|position| self.listing.held().rows().get(position));
                if let Some(id) = row.map(|row| row.item.id) {
                    // Activating a row chooses it first: Enter on a row that
                    // has the keyboard and is not the chosen one (Tab, then
                    // Enter) would otherwise open an article nobody told the
                    // reader about.
                    if self.rows.selected_id() != Some(id) {
                        if let Ok(at) = usize::try_from(position) {
                            self.rows.select(at, false);
                            self.rows.by_the_person();
                        }
                        self.chosen(&sender);
                    }
                    self.wanted = None;
                    self.stays_here();
                    let _ = sender.output(Output::Activated(id));
                }
            }
            Input::End => {
                self.stopped = false;
                self.wanted = Some(Wanted::Last);
                self.resolve_wanted(&sender);
            }
            Input::GiveUp => {
                self.wanted = None;
                self.stays_here();
            }
            Input::Retry => {
                self.stopped = false;
                let outcome = self.listing.on_event(&Event::Reload);
                self.apply(outcome, &sender);
            }
            Input::NewDay => self.refresh_rows(),
            Input::Woke(token) => {
                self.wake.fired(token);
                self.refresh_rows();
            }
        }
        self.finding.mirror(self.rows.context());
        self.sync_pages(&sender);
        self.keep_focus_promise();
        self.arm_the_minute(&sender);
    }
}

/// The three pages of the pane.
const ROWS: &str = "rows";
const EMPTY: &str = "empty";
const COMING: &str = "coming";
const RESULTS: &str = "results";

/// The Search button of the header: a toggle that is the bar's own switch, so
/// that the two never disagree, with the tooltip of the action (TAR-068).
fn search_button(bar: &Controller<SearchBar>) -> gtk::ToggleButton {
    let button = gtk::ToggleButton::new();
    if let Some(icon) = Id::Search.icon(false) {
        button.set_icon_name(icon);
    }
    Id::Search.set_tooltip(&button, false);
    bar.widget()
        .bind_property("search-mode-enabled", &button, "active")
        .bidirectional()
        .sync_create()
        .build();
    button
}

/// A flat button of the header that fires an action of the catalog, with its
/// icon and its tooltip.
fn header_button(id: Id) -> gtk::Button {
    let button = gtk::Button::new();
    if let Some(icon) = id.icon(false) {
        button.set_icon_name(icon);
    }
    button.set_action_name(Some(&id.detailed_name()));
    id.set_tooltip(&button, false);
    button
}

/// A header button that shows whether what it toggles is on, as the sidebar
/// button of the approved pictures does while the pane is there.
fn toggle_button(id: Id) -> gtk::ToggleButton {
    let button = gtk::ToggleButton::new();
    if let Some(icon) = id.icon(false) {
        button.set_icon_name(icon);
    }
    button.set_action_name(Some(&id.detailed_name()));
    id.set_tooltip(&button, false);
    button
}

fn is_connected(account: &Account) -> bool {
    matches!(account, Account::Connected { .. })
}

impl List {
    /// The count under the title: "12 articles", "0 articles" in a section
    /// that was emptied, and the name of the area when the library has nothing
    /// at all yet (`shell-empty-*` of the approved pictures).
    fn subtitle(&self) -> String {
        if self.area != Area::ToRead {
            return String::new();
        }
        if self.finding.showing() {
            return self.finding.subtitle();
        }
        match &self.facts {
            Some(facts) if facts.library_empty => gettext("To Read"),
            Some(facts) => {
                let count = u32::try_from(facts.here).unwrap_or(u32::MAX);
                ngettext("{} article", "{} articles", count).replace("{}", &facts.here.to_string())
            }
            None => String::new(),
        }
    }

    /// The name of the section, which its folder or its tag may change.
    fn rename(&mut self, name: String) {
        self.rows.set_label(&name);
        self.name = name;
        self.tell_scope();
    }

    /// Another section, or the same one called by its name again.
    fn show(&mut self, view: View, name: String, sender: &ComponentSender<Self>) {
        self.rename(name);
        if view == self.view {
            // The section is on screen already: its rows and its selection
            // stay.
            return;
        }
        // The search belongs to the section it was made in. The window is told
        // below that nothing is open now.
        let told_open = self.finding.told_open();
        self.close_search(sender, false);
        self.view = view;
        self.tell_scope();
        self.rows.context().view.set(view);
        self.rows.clear();
        self.wanted = None;
        self.brought_back = None;
        self.facts = None;
        self.loaded = false;
        self.failure = None;
        // The answer of the section before must not be taken for this one's:
        // the question goes on to a new ticket (`ask_counts`, below), it does
        // not start again from the first one.
        self.counts.asking = false;
        self.counts.again = false;
        self.looking.cancel();
        self.stopped = false;
        self.finding.guest = None;
        if self.reported.take().is_some() || told_open {
            self.open = None;
            let _ = sender.output(Output::Selected(None));
        }
        // The rows of the old section went with `clear`: what `show` says
        // about removing them is already done.
        let outcome = Outcome {
            changes: Vec::new(),
            ..self.listing.show(view)
        };
        self.apply(outcome, sender);
        self.ask_counts(sender);
    }

    /// What the core said.
    fn on_core(&mut self, event: &Event, sender: &ComponentSender<Self>) {
        self.finding_on_core(event, sender);
        match &event {
            Event::Reload | Event::Articles(_) | Event::Folders | Event::Tags => {
                if matches!(event, Event::Reload) {
                    self.stopped = false;
                }
                self.ask_counts(sender);
            }
            Event::Status(status) => {
                let connected = is_connected(&status.account);
                if connected != self.connected {
                    self.connected = connected;
                    self.rows.context().connected.set(connected);
                    self.rows.refresh_visible();
                    self.shown_empty = None;
                }
            }
            Event::Downloaded {
                item,
                came: Came::Images,
            } => {
                // An image that was missing may be there now.
                self.rows.context().thumbs.forget_misses();
                let at = self
                    .listing
                    .held()
                    .rows()
                    .iter()
                    .position(|row| row.item.id == *item);
                if let Some(at) = at {
                    self.rows.retry_thumbnail(at);
                }
            }
            _ => {}
        }
        let outcome = self.listing.on_event(event);
        self.apply(outcome, sender);
    }

    /// Applies what `Listing` said, in this order: the changes to the view, the
    /// questions to the core, the error to the person. Then what the list was
    /// waiting for.
    fn apply(&mut self, outcome: Outcome, sender: &ComponentSender<Self>) {
        let before = self.reported;
        let neighbors = self.neighbors();
        let seen = self.rows.selected_is_seen();
        let leaving: Vec<ItemId> = outcome
            .changes
            .iter()
            .filter_map(|change| match change {
                Change::Remove { item, .. } => Some(*item),
                _ => None,
            })
            .collect();
        if before.is_some_and(|item| leaving.contains(&item)) {
            self.rows.save_focus(&leaving);
        }
        self.rows.apply_all(outcome.changes);
        self.keep_selection(before, neighbors, seen);
        if let Some(item) = before {
            self.expect_back(item, sender);
        }
        for question in outcome.asks {
            self.run(question, sender);
        }
        if let Some(error) = outcome.error {
            // What was wanted down the list cannot come now, and no page is
            // asked for by itself again: one failure is one notice.
            self.wanted = None;
            self.stopped = true;
            // Shown, not swallowed: a line over the list and a toast.
            self.failure = Some(words::sentence(&error));
            self.services.toasts.error(&error);
        }
        self.resolve_wanted(sender);
        self.mark_the_guest(sender);
        self.tell_if_open_item_changed(sender);
    }

    /// The articles beside the selected row: the next, then the previous. Read
    /// from the view, which has not applied the changes yet: what `Listing`
    /// holds is already the news.
    fn neighbors(&self) -> [Option<ItemId>; 2] {
        let Some(at) = self.rows.selected() else {
            return [None, None];
        };
        [
            self.rows.id_at(at + 1),
            at.checked_sub(1).and_then(|before| self.rows.id_at(before)),
        ]
    }

    /// The selection after the changes: an article that was saved again leaves
    /// and comes back where it belongs, and is selected again where it is, with
    /// no jump and no second announcement; one that left for good gives the
    /// selection to the next row, or the one before it.
    fn keep_selection(
        &mut self,
        before: Option<ItemId>,
        neighbors: [Option<ItemId>; 2],
        seen: bool,
    ) {
        let Some(item) = before else {
            return;
        };
        if let Some(at) = self.position_of(item) {
            if self.rows.selected() != Some(at) {
                self.rows.select(at, false);
            }
            return;
        }
        let next = neighbors
            .into_iter()
            .flatten()
            .find_map(|neighbor| self.position_of(neighbor));
        match next {
            // The view moves to the next row only if the person was looking at
            // the one that left: far from the view, nothing moves.
            Some(at) => self.rows.select(at, seen),
            None => self.rows.unselect(),
        }
    }

    fn position_of(&self, item: ItemId) -> Option<usize> {
        self.listing
            .held()
            .rows()
            .iter()
            .position(|row| row.item.id == item)
    }

    /// The selection changed. The view says that it may have, many times in a
    /// row while rows come and go; what is told is where it ended.
    fn chosen(&mut self, sender: &ComponentSender<Self>) {
        let now = self.rows.selected_id();
        // Asked also when nothing is told: the list may have chosen the same
        // article at another place (it was saved again), and that word must
        // not be left for the person's next choice.
        let by_itself = self.rows.take_by_itself();
        if now == self.reported {
            return;
        }
        self.reported = now;
        self.chooser = if by_itself {
            Chooser::List
        } else {
            Chooser::Person
        };
        self.listing.select(now);
        if now.is_some() {
            // The person went elsewhere: what was waited for is not wanted.
            // The list went to the next row by itself, and the article that
            // came from outside is still wanted.
            if !by_itself {
                self.wanted = None;
                if now != self.brought_back {
                    self.brought_back = None;
                }
            }
            if !self.finding.showing() {
                self.finding.guest = None;
            }
        }
        self.open = now.and_then(|item| self.open_item(item));
        // While the results are on screen the window shows what the person
        // chose among them; the section's choice is told when they leave.
        if !self.finding.showing() {
            let _ = sender.output(Output::Selected(self.open));
        }
    }

    fn open_item(&self, item: ItemId) -> Option<OpenItem> {
        self.listing
            .held()
            .rows()
            .iter()
            .find(|row| row.item.id == item)
            .map(|row| OpenItem {
                id: row.item.id,
                archived: row.item.archived,
                liked: row.item.liked,
            })
    }

    /// The open article changed under the reader: favorited here, archived on
    /// the phone. The reader keeps its place.
    fn tell_if_open_item_changed(&mut self, sender: &ComponentSender<Self>) {
        let now = self.reported.and_then(|item| self.open_item(item));
        if now.is_some() && now != self.open {
            self.open = now;
            if let Some(open) = now {
                if !self.finding.showing() {
                    let _ = sender.output(Output::Updated(open));
                }
            }
        }
    }

    /// An article that arrives from outside: an undo, a result of the search,
    /// the button of a toast.
    fn select_from_outside(&mut self, item: ItemId, sender: &ComponentSender<Self>) {
        if self.select_among_results(item, sender) {
            return;
        }
        // The last one that came from outside is the one that stays, and that
        // is wanted again if news that is older than its arrival says that it
        // left.
        self.brought_back = Some(item);
        if let Some(at) = self.position_of(item) {
            self.wanted = None;
            self.rows.select(at, true);
            return;
        }
        self.wanted = Some(Wanted::Item {
            item,
            checked: None,
        });
        self.ask_where(item, sender);
    }

    /// Asks the core where an article is.
    fn ask_where(&mut self, item: ItemId, sender: &ComponentSender<Self>) {
        // If it belongs here, the pages are asked for until it comes.
        let ticket = self.looking.ask();
        let answer = self.services.core.item(item);
        ask(sender, async move {
            Input::Found(ticket, item, Box::new(answer.await))
        });
    }

    fn found(
        &mut self,
        ticket: Ticket,
        item: ItemId,
        answer: Result<Row, FacadeError>,
        sender: &ComponentSender<Self>,
    ) {
        if !self.looking.is_current(ticket) {
            return;
        }
        match answer {
            Ok(row) if row.belongs_to(self.view) => {
                match &mut self.wanted {
                    Some(Wanted::Item {
                        item: wanted,
                        checked,
                        ..
                    }) if *wanted == item => *checked = Some(row.position()),
                    // News older than its arrival took it out of the list, and
                    // the list has dropped the wish: it is here after all.
                    None if self.brought_back == Some(item) => {
                        self.wanted = Some(Wanted::Item {
                            item,
                            checked: Some(row.position()),
                        });
                    }
                    _ => {}
                }
                self.resolve_wanted(sender);
            }
            // It does not belong in this section: nothing to wait for.
            Ok(_) => self.forget(item),
            // The event that brings it (an undo's) is on its way: the article
            // is remembered until the row comes.
            Err(FacadeError::Library(LibraryError::NotFound)) => {}
            Err(error) => self.services.toasts.error(&error),
        }
    }

    /// Gives up the wish for this article, and for no other: the person may
    /// have asked for something else (End, J) while the core was thinking.
    fn forget(&mut self, item: ItemId) {
        if matches!(self.wanted, Some(Wanted::Item { item: wanted, .. }) if wanted == item) {
            self.wanted = None;
        }
    }

    /// What was wanted, as far as the rows now allow: select it, or ask for
    /// the next page.
    fn resolve_wanted(&mut self, sender: &ComponentSender<Self>) {
        let more = match self.wanted.clone() {
            None => return,
            Some(Wanted::Item { item, checked, .. }) => {
                if let Some(at) = self.position_of(item) {
                    self.wanted = None;
                    self.rows.select(at, true);
                    return;
                }
                // Not before the core said where it is; and when it falls in
                // the part that is held, the event that brings it comes.
                let Some(position) = checked else { return };
                match self.listing.held().next_page() {
                    Some(last) => position > Position::from(last),
                    None => false,
                }
            }
            Some(Wanted::After(item)) => match self.position_of(item) {
                Some(at) if at + 1 < self.rows.len() => {
                    self.wanted = None;
                    self.rows.select(at + 1, true);
                    self.rows.by_the_person();
                    return;
                }
                Some(_) if self.listing.held().next_page().is_some() => true,
                _ => {
                    self.wanted = None;
                    return;
                }
            },
            Some(Wanted::Last) => {
                if self.listing.held().next_page().is_none() && !self.listing.is_loading() {
                    self.wanted = None;
                    if let Some(at) = self.rows.last_position() {
                        self.rows.select(at, true);
                        self.rows.by_the_person();
                    }
                    return;
                }
                true
            }
        };
        if more {
            if let Some(question) = self.listing.more() {
                self.run(question, sender);
            }
        }
    }

    /// The person acted on the row that the list went to by itself.
    fn stays_here(&mut self) {
        if self.reported.is_some() && self.reported != self.brought_back {
            self.brought_back = None;
        }
    }

    /// J and K, and the actions of the same name: the next or the previous
    /// article. With none selected, either one starts at the first.
    fn step(&mut self, delta: isize, sender: &ComponentSender<Self>) {
        if self.finding.showing() {
            self.step_result(delta, sender);
            return;
        }
        let rows = self.listing.held().rows();
        let Some(at) = self.rows.selected() else {
            // A result that is not of this section is open: the row that was
            // chosen before it is the one to go on from.
            let at = self.row_to_go_on_from().unwrap_or(0);
            if !rows.is_empty() {
                self.rows.choose(at);
            }
            return;
        };
        if delta > 0 {
            if at + 1 < rows.len() {
                self.rows.choose(at + 1);
            } else if let Some(row) = rows.get(at) {
                // The next page has the next row.
                self.stopped = false;
                self.wanted = Some(Wanted::After(row.item.id));
                self.resolve_wanted(sender);
            }
        } else if let Some(before) = at.checked_sub(1) {
            self.rows.choose(before);
        }
    }

    /// An article left this section: the next one is selected, at once, and
    /// the row goes when the core says so.
    fn left(&mut self, item: ItemId, sender: &ComponentSender<Self>) {
        let wished =
            matches!(self.wanted, Some(Wanted::Item { item: wanted, .. }) if wanted == item);
        if wished {
            self.wanted = None;
        }
        if self.reported != Some(item) {
            // The wish was dropped for a reading that may be older than the
            // undo: the core says whether it was right.
            if wished && self.brought_back == Some(item) {
                self.ask_where(item, sender);
            }
            return;
        }
        let [next, before] = self.neighbors();
        match next.or(before).and_then(|other| self.position_of(other)) {
            Some(at) => self.rows.select(at, true),
            None => self.rows.unselect(),
        }
        // One that an undo brought back is told to have left by a reading that
        // is older than the undo: the core says whether it is here.
        if self.brought_back == Some(item) {
            self.ask_where(item, sender);
        }
    }

    /// An article that an undo brought back left by news that is older than the
    /// undo: it is on its way back, and it is selected again when the row
    /// comes, whichever of the two came first. The core says whether it is
    /// true.
    fn expect_back(&mut self, item: ItemId, sender: &ComponentSender<Self>) {
        if self.brought_back == Some(item) && self.position_of(item).is_none() {
            self.ask_where(item, sender);
        }
    }

    /// Asks for what the core says of the library: one question at a time, and
    /// not more than once a second while the articles keep changing.
    fn ask_counts(&mut self, sender: &ComponentSender<Self>) {
        if self.counts.asking {
            self.counts.again = true;
            return;
        }
        self.counts.asking = true;
        let ticket = self.counts.latest.ask();
        let tag = match self.view {
            View::Tag(tag) => Some(tag),
            _ => None,
        };
        let answer = self.services.core.sidebar(0, tag);
        ask(sender, async move { Input::Counts(ticket, answer.await) });
    }

    fn counted(
        &mut self,
        ticket: Ticket,
        answer: Result<Sidebar, FacadeError>,
        sender: &ComponentSender<Self>,
    ) {
        if !self.counts.latest.is_current(ticket) {
            return;
        }
        // A count that cannot be read leaves the header as it was: the load of
        // the rows tells the person when the library cannot be read.
        if let Ok(sidebar) = answer {
            self.facts = Some(Facts::of(&sidebar, self.view));
        }
        if std::mem::take(&mut self.counts.again) {
            let input = sender.input_sender().clone();
            relm4::spawn_local(async move {
                glib::timeout_future(COUNTS_EVERY).await;
                let _ = input.send(Input::CountsAgain);
            });
        } else {
            self.counts.asking = false;
        }
    }

    /// Asks the core. The work starts on the core's runtime now; the future
    /// only waits, on GTK's loop.
    fn run(&self, question: Ask, sender: &ComponentSender<Self>) {
        let core = &self.services.core;
        match question {
            Ask::Reload { ticket, view, size } => {
                let answer = core.list(view, None, size);
                ask(sender, async move { Input::Reloaded(ticket, answer.await) });
            }
            Ask::Page {
                ticket,
                view,
                after,
                size,
            } => {
                let answer = core.list(view, Some(after), size);
                ask(sender, async move { Input::Paged(ticket, answer.await) });
            }
            Ask::Rows(question) => {
                let answer = core.rows(question.items.clone());
                ask(sender, async move { Input::Rows(question, answer.await) });
            }
        }
    }

    /// Arms the timer for the next minute of the clock: the dates are read
    /// again then. A timer that is armed for the same moment stays.
    fn arm_the_minute(&mut self, sender: &ComponentSender<Self>) {
        let now = (self.rows.context().clock.get())();
        let left = 60 - now.rem_euclid(60);
        let input = sender.input_sender().clone();
        self.wake.arm(
            Some(std::time::Duration::from_secs(left.unsigned_abs())),
            false,
            move |token| {
                let _ = input.send(Input::Woke(token));
            },
        );
    }

    /// Toggle Sidebar or Back, by the arrangement (`shell.md`, "Headers").
    fn arrange_header(&self) {
        let narrow = self.layout == Layout::Pages;
        self.toggle_sidebar.set_visible(!narrow);
        self.back.set_visible(narrow);
    }

    /// Gives the keyboard if `Input::Focus` is waiting for it and the rows (or
    /// the empty state) are there; forgets it if the person put the keyboard
    /// somewhere else in the meantime.
    fn keep_focus_promise(&mut self) {
        let Some(before) = self.focus_wanted.as_ref() else {
            return;
        };
        // Never from the person who is typing in the search.
        if self.typing() || !self.rows.keyboard_is_free(before.0.as_ref()) {
            self.focus_wanted = None;
            return;
        }
        let done = match self.pages.visible_child_name().as_deref() {
            Some(ROWS) => self.rows.give_focus_at(self.row_to_go_on_from()),
            Some(EMPTY) => self
                .empty_page
                .child()
                .is_some_and(|page| page.child_focus(gtk::DirectionType::TabForward)),
            // The page of an area that is not here yet has nothing to focus.
            Some(COMING) => true,
            Some(RESULTS) => {
                let _ = self.finding.rows.give_focus();
                true
            }
            _ => false,
        };
        if done {
            self.focus_wanted = None;
        }
    }

    /// Says when there is nothing to choose from, and when there is again. While
    /// the rows of another section come, what was said stays.
    fn tell_if_empty(&mut self, sender: &ComponentSender<Self>) {
        let no_list = self.area != Area::ToRead;
        let settled = no_list || (self.loaded && !self.listing.is_loading());
        let empty = no_list || self.listing.held().is_empty();
        // The choice goes first: it may still be the article that left.
        let chosen = !no_list && empty && self.reported.is_some();
        if settled && !chosen && empty != self.told_empty.unwrap_or_default() {
            self.told_empty = Some(empty);
            let _ = sender.output(Output::Empty(empty));
        }
    }

    /// What the pane shows: the rows, the empty state of the section when it
    /// has none, or the page of an area that has no list yet.
    fn sync_pages(&mut self, sender: &ComponentSender<Self>) {
        self.tell_if_empty(sender);
        // Only To Read has a list to search for now.
        self.search_button.set_sensitive(self.area == Area::ToRead);
        // Save an Article is To Read's only (`shell.md`, the panes).
        self.save.widget().set_visible(self.area == Area::ToRead);
        if self.area != Area::ToRead {
            self.coming.set_child(Some(&coming::page(self.area)));
            self.pages.set_visible_child_name(COMING);
            return;
        }
        if self.finding.showing() {
            self.pages.set_visible_child_name(RESULTS);
            return;
        }
        self.banner.set_revealed(self.failure.is_some());
        self.banner
            .set_title(self.failure.as_deref().unwrap_or_default());
        let empty = if self.loaded && !self.listing.is_loading() && self.listing.held().is_empty() {
            self.facts
                .as_ref()
                .map(|facts| Empty::of(self.view, &self.name, facts, self.connected))
        } else {
            None
        };
        if let Some(empty) = empty {
            if self.shown_empty.as_ref() != Some(&empty) {
                self.empty_page.set_child(Some(&empty.page()));
                self.shown_empty = Some(empty);
            }
            self.pages.set_visible_child_name(EMPTY);
        } else {
            self.shown_empty = None;
            self.pages.set_visible_child_name(ROWS);
        }
    }
}
