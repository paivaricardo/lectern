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
mod menus;
mod plan;
mod sidebar;

use std::time::Duration;

use gettextrs::gettext;
use lectern_core::facade::row::Sidebar;
use lectern_core::facade::state::Account;
use lectern_core::facade::{Event, FacadeError};
use relm4::{
    adw, gtk, Component, ComponentController, ComponentParts, ComponentSender, Controller,
    SimpleComponent,
};

use gtk::prelude::*;

use crate::actions::catalog::Id;
use crate::contract::{Area, Destination, ItemId, Layout, Services, View, INBOX};
use crate::core::latest::{Latest, Ticket};
use crate::core::{ask, listen};
use crate::status::{self, Status};
use plan::{Target, TOP_TAGS};
use sidebar::ToRead;

/// How often the counts are read again while a pull brings articles that
/// nobody listed (`Articles::Unknown`).
const UNKNOWN_EVERY: Duration = Duration::from_secs(1);

/// The sections pane.
pub struct Sections {
    area: Area,
    view: View,
    /// The name that the list was last given for `view`.
    name: String,
    layout: Layout,
    services: Services,
    status: Controller<Status>,

    header: adw::HeaderBar,
    switcher: adw::ViewSwitcher,
    title: adw::WindowTitle,
    bar: adw::ViewSwitcherBar,
    stack: adw::ViewStack,
    sidebar: ToRead,

    /// The last answer of the core.
    data: Option<Sidebar>,
    /// An account is connected: what only Lectern has is marked.
    connected: bool,
    /// "Show All Tags" was pressed: the answers have all the tags. Kept while
    /// the app is open, not between one opening and the next.
    all_tags: bool,
    /// Whether `data` has all the tags: what the question that gave it asked.
    data_all: bool,
    reads: Reads,
    /// A folder or a tag that `Input::Select` named and the core must still
    /// confirm.
    pending: Option<View>,
}

/// How the sidebar is read: only the last answer counts, and one question is
/// out at a time.
#[derive(Default)]
struct Reads {
    latest: Latest,
    out: Option<Ticket>,
    /// An event came while a question was out: ask again when it is answered.
    again: bool,
    /// A read failed and the person was told: not again until one works.
    failing: bool,
    /// `Articles::Unknown` is waiting for its second.
    throttled: bool,
    /// The tag whose count the question out asked: an answer that does not
    /// hold the tag on screen is the answer to another question when this is
    /// not the tag on screen.
    tag: Option<crate::contract::TagId>,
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
    /// An article is being dragged, and this says who takes it: the sidebar
    /// dims the rows that refuse, and refuses the drop there. `None`: the
    /// drag ended, or the answer is not known yet.
    Accepting(Option<crate::folders::Accepting>),

    // What follows is this screen's own wiring: nobody else sends it.
    /// What the core says.
    Core(Event),
    /// The core's answer to a question about the sidebar.
    Sidebar(Ticket, Result<Sidebar, FacadeError>),
    /// The person chose an area on the switcher.
    AreaPicked(Area),
    /// The selection of the sidebar moved to a row (by a click or by a key).
    Picked(Target),
    /// A row was activated, by a click or Enter: also the one that was already
    /// selected.
    Activated(Target),
    /// The menu of a row opened.
    MenuOpened(Target),
    /// An article was dropped on a row that takes it.
    Dropped { item: ItemId, to: Destination },
    /// The second of `Articles::Unknown` went by.
    Throttled,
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
    /// The person chose a section before the answer of the last
    /// `Input::Select`, which will not come: said before the `ViewChosen` of
    /// theirs, or before the `Entered` of the one on screen. The window
    /// forgets what it wanted to do there.
    GaveUp,
    /// The folder or the tag on screen has another name now, from here or from
    /// the phone: only the title of the list changes. `ViewChosen` is for
    /// another section, and takes the selection away.
    Renamed(String),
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

impl SimpleComponent for Sections {
    type Init = Init;
    type Input = Input;
    type Output = Output;
    type Root = adw::ToolbarView;
    type Widgets = ();

    fn init_root() -> Self::Root {
        adw::ToolbarView::new()
    }

    fn init(
        init: Self::Init,
        root: Self::Root,
        sender: ComponentSender<Self>,
    ) -> ComponentParts<Self> {
        // The first event is `Reload`, which reads the sidebar.
        listen(&init.services.core, &sender, Input::Core);
        let status = Status::builder()
            .launch(status::Init {
                services: init.services.clone(),
            })
            .detach();

        let sidebar = ToRead::new(sender.input_sender());
        let stack = adw::ViewStack::new();
        for area in Area::ALL {
            // Only To Read has sections today: the other three areas show
            // their page in the list (`coming`), and an empty pane here.
            let child: gtk::Widget = if area == Area::ToRead {
                sidebar.widget.clone().upcast()
            } else {
                gtk::Box::new(gtk::Orientation::Vertical, 0).upcast()
            };
            stack.add_titled_with_icon(
                &child,
                Some(page_name(area)),
                &switcher_title(area),
                area_id(area)
                    .icon(false)
                    .unwrap_or("image-missing-symbolic"),
            );
        }
        stack.set_visible_child_name(page_name(init.area));
        stack.connect_visible_child_name_notify({
            let input = sender.input_sender().clone();
            move |stack| {
                let area = stack.visible_child_name().and_then(|name| area_of(&name));
                if let Some(area) = area {
                    let _ = input.send(Input::AreaPicked(area));
                }
            }
        });

        let switcher = adw::ViewSwitcher::builder()
            .policy(adw::ViewSwitcherPolicy::Narrow)
            .stack(&stack)
            .build();
        let bar = adw::ViewSwitcherBar::builder().stack(&stack).build();
        name_buttons(&switcher);
        name_buttons(&bar);
        keep_the_names_whole(&switcher);
        let title = adw::WindowTitle::new(&area_title(init.area), "");
        let header = adw::HeaderBar::new();
        header.set_title_widget(Some(&switcher));

        root.add_css_class("sections-root");
        root.add_top_bar(&header);
        root.set_content(Some(&stack));
        root.add_bottom_bar(status.widget());
        root.add_bottom_bar(&bar);

        let connected = matches!(
            init.services.core.status().account,
            Account::Connected { .. }
        );
        let model = Self {
            area: init.area,
            view: init.view,
            name: view_name(init.view),
            layout: Layout::Split,
            services: init.services,
            status,
            header,
            switcher,
            title,
            bar,
            stack,
            sidebar,
            data: None,
            connected,
            all_tags: false,
            data_all: false,
            reads: Reads::default(),
            pending: None,
        };
        ComponentParts { model, widgets: () }
    }

    fn update(&mut self, message: Self::Input, sender: ComponentSender<Self>) {
        match message {
            Input::Area(area) => self.show_area(area),
            Input::Select(view) => self.select(view, &sender),
            Input::Layout(layout) => self.set_layout(layout),
            Input::Action(Id::AreaDiscover) => self.choose_area(Area::Discover, &sender),
            Input::Action(Id::AreaToRead) => self.choose_area(Area::ToRead, &sender),
            Input::Action(Id::AreaDocuments) => self.choose_area(Area::Documents, &sender),
            Input::Action(Id::AreaBooks) => self.choose_area(Area::Books, &sender),
            Input::Action(Id::SyncNow) => self.status.emit(status::Input::Action(Id::SyncNow)),
            Input::Action(_) => {}
            Input::Accepting(accepting) => self.sidebar.accepting(accepting),

            Input::Core(event) => self.on_event(&event, &sender),
            Input::Sidebar(ticket, answer) => {
                if self.reads.latest.is_current(ticket) {
                    self.reads.out = None;
                    self.answered(answer, &sender);
                    if self.reads.again {
                        self.refresh(false, &sender);
                    }
                }
            }
            Input::AreaPicked(area) => {
                if area != self.area {
                    self.area = area;
                    self.title.set_title(&area_title(area));
                    let _ = sender.output(Output::AreaChosen(area));
                }
            }
            Input::Picked(target) => match target {
                Target::View(view) => {
                    if view != self.view {
                        self.choose(view, &sender);
                    }
                }
                // They are not sections: the selection goes back at once to the
                // one on screen, and the activation that follows does what they
                // say.
                Target::ShowAll | Target::NewFolder => self.sidebar.select(self.view),
            },
            Input::Activated(target) => match target {
                Target::View(view) => {
                    // A click moved the selection (and said so) just before;
                    // Enter on a row that the arrows reached did the same. What
                    // is left is to say that the person is done.
                    if view == self.view {
                        // The person stays here, whatever the window asked for.
                        self.give_up(&sender);
                    } else {
                        self.choose(view, &sender);
                    }
                    let _ = sender.output(Output::Entered);
                }
                Target::ShowAll => {
                    self.all_tags = !self.all_tags;
                    self.refresh(true, &sender);
                }
                Target::NewFolder => {
                    // The window answers it: this screen only has the row.
                    let _ = self
                        .sidebar
                        .widget
                        .activate_action(&Id::NewFolder.detailed_name(), None);
                }
            },
            Input::MenuOpened(target) => {
                if let Target::View(view) = target {
                    let _ = sender.output(Output::MenuOpened(view));
                }
            }
            Input::Dropped { item, to } => {
                let _ = sender.output(Output::Drop { item, to });
            }
            Input::Throttled => {
                self.reads.throttled = false;
                self.refresh(false, &sender);
            }
        }
    }
}

impl Sections {
    /// Another area on screen, with no word to the window.
    fn show_area(&mut self, area: Area) {
        self.area = area;
        self.stack.set_visible_child_name(page_name(area));
        self.title.set_title(&area_title(area));
    }

    /// The person asked for an area with its key.
    fn choose_area(&mut self, area: Area, sender: &ComponentSender<Self>) {
        if area != self.area {
            self.show_area(area);
            let _ = sender.output(Output::AreaChosen(area));
        }
    }

    fn set_layout(&mut self, layout: Layout) {
        self.layout = layout;
        let pages = layout == Layout::Pages;
        self.sidebar.set_page_mode(pages);
        // The header would not hold the switcher with the window's buttons in
        // 400 sp: the area's name is its title, and the switcher is a bar.
        if pages {
            self.header.set_title_widget(Some(&self.title));
        } else {
            self.header.set_title_widget(Some(&self.switcher));
        }
        self.bar.set_reveal(pages);
        // Only a bar that shows has the 3 px under its buttons (sections.css).
        if pages {
            self.bar.add_css_class("sections-bar-shown");
        } else {
            self.bar.remove_css_class("sections-bar-shown");
        }
    }

    /// What the window or an undo asks for. It answers at once when it knows
    /// the section, and asks the core only for a folder or a tag that it does
    /// not know yet: one that has just been made, or a tag outside the most
    /// used.
    fn select(&mut self, view: View, sender: &ComponentSender<Self>) {
        // The data is as new as the events: while a question is out, one of
        // them may not be in it (a folder that was deleted), and a section that
        // has gone must not be answered with itself and then with Inbox. The
        // three fixed sections are always there, and wait for nothing.
        let fixed = matches!(view, View::Inbox | View::Liked | View::Archive);
        let known = self
            .known_name(view)
            .filter(|_| fixed || self.reads.out.is_none());
        if let Some(name) = known {
            self.pending = None;
            self.go(view, name, sender);
            self.render();
            if view != INBOX {
                // The count of the tag on screen comes with the next answer.
                self.refresh(false, sender);
            }
        } else {
            self.pending = Some(view);
            self.refresh(true, sender);
        }
    }

    /// The person chose a section on the sidebar.
    fn choose(&mut self, view: View, sender: &ComponentSender<Self>) {
        let Some(name) = self.known_name(view) else {
            return;
        };
        self.give_up(sender);
        self.go(view, name, sender);
        self.render();
        self.refresh(false, sender);
    }

    /// A `Select` that has not been answered will not be: the person chose a
    /// section first, and the window is told before it hears which.
    fn give_up(&mut self, sender: &ComponentSender<Self>) {
        if self.pending.take().is_some() {
            let _ = sender.output(Output::GaveUp);
        }
    }

    /// `view` is the section on screen, and the window is told.
    fn go(&mut self, view: View, name: String, sender: &ComponentSender<Self>) {
        self.view = view;
        self.name.clone_from(&name);
        let _ = sender.output(Output::ViewChosen { view, name });
    }

    /// The name of `view`, while the core has it.
    fn known_name(&self, view: View) -> Option<String> {
        match view {
            View::Inbox | View::Liked | View::Archive => Some(view_name(view)),
            _ => self
                .data
                .as_ref()
                .and_then(|data| plan::name_of(data, view)),
        }
    }

    fn render(&self) {
        match &self.data {
            Some(data) => self.sidebar.show(
                &plan::groups(data, self.view, self.connected, self.data_all),
                self.view,
                self.connected,
            ),
            None => self
                .sidebar
                .show(&plan::fixed(self.view), self.view, self.connected),
        }
    }

    fn on_event(&mut self, event: &Event, sender: &ComponentSender<Self>) {
        use lectern_core::facade::events::Articles;

        match event {
            Event::Reload => {
                // A new library may be of another account (`status` does the
                // same).
                let status = self.services.core.status();
                self.set_connected(&status);
                self.refresh(false, sender);
            }
            Event::Folders
            | Event::Tags
            | Event::Articles(Articles::Changed { .. } | Articles::Removed { .. }) => {
                self.refresh(false, sender);
            }
            // A pull that brings many articles says so once for all of them:
            // the counts are read again at most once a second.
            Event::Articles(Articles::Unknown) => {
                if !self.reads.throttled {
                    self.reads.throttled = true;
                    let input = sender.input_sender().clone();
                    relm4::spawn_local(async move {
                        gtk::glib::timeout_future(UNKNOWN_EVERY).await;
                        let _ = input.send(Input::Throttled);
                    });
                }
            }
            Event::Status(status) => self.set_connected(status),
            _ => {}
        }
    }

    /// Whether an account is connected, which marks what only Lectern has.
    fn set_connected(&mut self, status: &lectern_core::facade::state::Status) {
        let connected = matches!(status.account, Account::Connected { .. });
        if connected != self.connected {
            self.connected = connected;
            self.render();
        }
    }

    /// The tag whose count the next question asks for: the one on screen, or
    /// the one that is about to be.
    fn wanted_tag(&self) -> Option<crate::contract::TagId> {
        plan::open_tag(self.pending.unwrap_or(self.view))
    }

    /// Asks the core for the sidebar. One question is out at a time: an event
    /// that comes meanwhile is answered by asking once more when this one is
    /// back (`force` asks at once, and the old answer is dropped).
    fn refresh(&mut self, force: bool, sender: &ComponentSender<Self>) {
        if self.reads.out.is_some() && !force {
            self.reads.again = true;
            return;
        }
        self.reads.again = false;
        let ticket = self.reads.latest.ask();
        self.reads.out = Some(ticket);
        self.reads.tag = self.wanted_tag();
        let top = if self.all_tags { usize::MAX } else { TOP_TAGS };
        let answer = self.services.core.sidebar(top, self.wanted_tag());
        ask(sender, async move { Input::Sidebar(ticket, answer.await) });
    }

    /// What the core said about the sidebar.
    fn answered(&mut self, answer: Result<Sidebar, FacadeError>, sender: &ComponentSender<Self>) {
        match answer {
            Err(error) => {
                // Said once, not at each event of a pull that goes on failing.
                if !self.reads.failing {
                    self.reads.failing = true;
                    self.services.toasts.error(&error);
                }
                // With nothing to show, the three sections stand there with no
                // counts, and the person can still choose one.
                if self.data.is_none() {
                    self.render();
                }
                // The window waits for the section it asked for: the old data
                // answers, or Inbox.
                if let Some(view) = self.pending.take() {
                    match self.known_name(view) {
                        Some(name) => self.go(view, name, sender),
                        None => self.go(INBOX, view_name(INBOX), sender),
                    }
                    self.render();
                }
            }
            Ok(data) => {
                self.reads.failing = false;
                let target = self.pending.unwrap_or(self.view);
                let name = plan::name_of(&data, target);
                // A tag that is not in this answer may be only a tag that was
                // not asked for: the question went out before it was chosen.
                // Asked again, with the tag, the core will say.
                if name.is_none()
                    && plan::open_tag(target).is_some_and(|tag| self.reads.tag != Some(tag))
                {
                    self.reads.again = true;
                    return;
                }
                self.data = Some(data);
                // Only the last question counts (pressing the row asks at once,
                // and drops the one out), and it asked in the mode of now.
                self.data_all = self.all_tags;
                let pending = self.pending.take();
                match name {
                    Some(name) if pending.is_some() => self.go(target, name, sender),
                    // Another name, or the first time that it is known: only
                    // the title of the list changes.
                    Some(name) => {
                        if name != self.name {
                            self.name.clone_from(&name);
                            let _ = sender.output(Output::Renamed(name));
                        }
                    }
                    // The folder or the tag is gone: its articles are in Inbox.
                    None => self.go(INBOX, view_name(INBOX), sender),
                }
                self.render();
            }
        }
    }
}

/// The name of a section for the header of the list. The sidebar knows the
/// title of a folder or a tag and says it when it reads them; here only the
/// three sections that every library has.
pub(crate) fn view_name(view: View) -> String {
    match view {
        View::Inbox => gettext("Inbox"),
        View::Liked => gettext("Favorites"),
        View::Archive => gettext("Archive"),
        View::Folder(_) | View::Tag(_) => String::new(),
    }
}

/// The title of the pane while the switcher is not in the header.
pub fn area_title(area: Area) -> String {
    area_id(area).label()
}

/// The label of the area's button on the switcher, which has room for the
/// short name.
fn switcher_title(area: Area) -> String {
    match area {
        Area::Documents => gettext("Documents"),
        _ => area_id(area).label(),
    }
}

/// The action of the area: its name, icon and key.
fn area_id(area: Area) -> Id {
    match area {
        Area::Discover => Id::AreaDiscover,
        Area::ToRead => Id::AreaToRead,
        Area::Documents => Id::AreaDocuments,
        Area::Books => Id::AreaBooks,
    }
}

/// The name of the page of the stack.
fn page_name(area: Area) -> &'static str {
    match area {
        Area::Discover => "discover",
        Area::ToRead => "to-read",
        Area::Documents => "documents",
        Area::Books => "books",
    }
}

fn area_of(page: &str) -> Option<Area> {
    Area::ALL.into_iter().find(|area| page_name(*area) == page)
}

/// A tooltip with the name and the key on each button of a switcher.
/// `AdwViewStackPage` has no tooltip (`icons.md`, "Shell"), so the buttons of
/// the switcher, which are in the order of the pages, are reached by walking
/// the widget tree.
fn name_buttons(switcher: &impl IsA<gtk::Widget>) {
    fn collect(widget: &gtk::Widget, found: &mut Vec<gtk::ToggleButton>) {
        if let Some(button) = widget.downcast_ref::<gtk::ToggleButton>() {
            found.push(button.clone());
        }
        let mut child = widget.first_child();
        while let Some(next) = child {
            collect(&next, found);
            child = next.next_sibling();
        }
    }
    let mut buttons = Vec::new();
    collect(switcher.upcast_ref(), &mut buttons);
    for (button, area) in buttons.iter().zip(Area::ALL) {
        // The visible label is the name; only the tooltip adds the key.
        button.set_tooltip_markup(Some(&area_id(area).tooltip_markup(false)));
    }
}

/// The names on the switcher are never cut: the pane is as wide as the longest
/// asks, since its buttons are equal (`shell.md`, "The area selector"). 296 sp is
/// what "Documents" takes; "Documentos", in Portuguese, takes 321.
fn keep_the_names_whole(widget: &impl IsA<gtk::Widget>) {
    if let Some(label) = widget
        .upcast_ref::<gtk::Widget>()
        .downcast_ref::<gtk::Label>()
    {
        label.set_ellipsize(gtk::pango::EllipsizeMode::None);
    }
    let mut child = widget.first_child();
    while let Some(next) = child {
        keep_the_names_whole(&next);
        child = next.next_sibling();
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod pictures;

#[cfg(test)]
mod window_tests;
