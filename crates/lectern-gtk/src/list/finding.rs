// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What a search finds, and how the list shows it (TAR-068; `shell.md`, "The
//! search"): the results are a list of their own, on their own page of the
//! pane, over the section's, which a search never touches. Closing the search
//! shows the section again as it was: its rows, its scroll and its selection,
//! with no new question to the core.
//!
//! **The rules**, each with a test in `search/tests.rs`:
//!
//! - One search is on its way, the last one: asking for another drops the old
//!   `Attempt`, which stops it in the core. A text with no word to look for
//!   (`Ok(None)` of the current question) leaves the section on screen; an
//!   answer of a search that was replaced is dropped.
//! - The results keep the order of the search (the best first), in pages read
//!   by their place in it; they end where the start reaches the count, not on a
//!   short page, which only says that some article left since.
//! - A core event in the middle of a search does not redo it nor take the row
//!   from under the person: the row that changed is updated where it is, the
//!   one that was deleted goes, and the rest waits for the next search.
//! - The window is told of a choice among the results. When the search ends
//!   the article that is open stays open: nobody loses what they are reading
//!   because they closed the search that found it. The section marks it if it
//!   is one of its rows; if it is not, no row is marked, and the next key goes
//!   on from the row that was ([`Guest`]).
//! - A screen reader hears how many results came, once for each search.

use std::collections::{BTreeSet, HashSet};

use gettextrs::{gettext, ngettext};
use lectern_core::facade::answer::Search;
use lectern_core::facade::events::{Articles, Came};
use lectern_core::facade::row::Row;
use lectern_core::facade::{Event, FacadeError};
use lectern_core::library::search::Scope;
use relm4::{adw, gtk, ComponentController, ComponentSender};

use adw::prelude::*;

use super::row::Context;
use super::rows::{Callbacks, Rows};
use super::{search, Chooser, Input, List, Output};
use crate::actions::catalog::Id;
use crate::contract::{Area, ItemId, OpenItem, View, INBOX};
use crate::core::latest::{Latest, Ticket};
use crate::core::rows::{Change, Question, Refresh};
use crate::core::{ask, ask_while_wanted, Wanted as OnItsWay};
use crate::sections::area_title;
use crate::status::announce;

/// How many results one page has.
pub(super) const PAGE: usize = 50;

const ROWS: &str = "rows";
const NONE: &str = "none";

/// What the results say to the list.
#[derive(Debug)]
pub enum Message {
    /// The core answered the search: `None` has no word to look for.
    Answered(Ticket, Result<Option<Search>, FacadeError>),
    /// The first page of what it found.
    First(Ticket, Result<Vec<Row>, FacadeError>),
    /// A later page; the place it began at.
    Page(Ticket, usize, Result<Vec<Row>, FacadeError>),
    /// The answer about some results that changed.
    Rows(Question, Result<Vec<Row>, FacadeError>),
    /// Whether the article that an undo brought back to the results is still in
    /// the library, after news that it was deleted.
    Returned(ItemId, Result<(), FacadeError>),
    /// The selection of the results may have changed.
    Chosen,
    /// Enter, or a click, on the result at this position.
    Activate(u32),
    /// The person came near the last result held.
    More,
    /// End: the last result.
    End,
    /// A key that goes up: what was wanted down the list is given up.
    GiveUp,
    /// The window became the one in use: the day may have turned.
    Refresh,
    /// Enter in the entry: the keyboard goes to the results, when they are here.
    Take,
    /// The text of the entry is another one: what is on its way is not wanted.
    Typing,
    /// Esc in the results: the search closes.
    Close,
}

/// What is wanted further down than what is held.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pending {
    /// The result after this one.
    After(ItemId),
    /// This one: an undo returns to it.
    Item(ItemId),
    /// The last result.
    Last,
}

/// The question that is on its way, with what is needed to use its answer.
pub(super) struct Coming {
    scope: Scope,
    /// The scope is the whole library: the rows name their places.
    whole: bool,
    search: Option<Search>,
    /// Enter was pressed before the results came: the keyboard goes to them
    /// when they do.
    enter: bool,
    /// The article that an undo returns to.
    item: Option<ItemId>,
}

/// The results that are on screen.
pub(super) struct Found {
    search: Search,
    /// Whether the rows name their places.
    whole: bool,
    pub(super) held: Vec<Row>,
    ids: HashSet<ItemId>,
    /// What was deleted since the search: a page read before cannot bring it
    /// back.
    gone: BTreeSet<ItemId>,
    /// The article that an undo brought back to these results: news that it
    /// was deleted may be older than the undo, and the core says if it is.
    returned: Option<ItemId>,
    /// Where the next page begins in the search.
    pub(super) next: usize,
    pub(super) total: usize,
    /// How many of the results were deleted since.
    lost: usize,
    /// A page failed: none is asked for by itself until a key of the person.
    stopped: bool,
    pending: Option<Pending>,
    /// What the window shows while the results are on screen.
    pub(super) told: Option<OpenItem>,
}

/// The article that the reader shows and the section on screen does not have:
/// a result that stayed open when the search ended.
pub(super) struct Guest {
    pub(super) open: OpenItem,
    /// The article that the section had chosen before: the keyboard goes on
    /// from its row.
    pub(super) instead_of: Option<ItemId>,
}

/// The results, their page, and what is on its way.
pub struct Finding {
    pub(super) guest: Option<Guest>,
    pub(super) page: gtk::Stack,
    none: adw::Bin,
    pub(super) rows: Rows,
    /// The last question asked: only its answer counts.
    pub(super) latest: Latest,
    pub(super) coming: Option<Coming>,
    /// The search, or its first page, on its way. Dropped, it stops.
    pub(super) asking: Option<OnItsWay>,
    pub(super) pages: Latest,
    pub(super) paging: Option<OnItsWay>,
    refresh: Refresh,
    pub(super) found: Option<Found>,
    /// The window was told of a text to search for, and not yet that it ended.
    said: bool,
    /// The text of the search that an undo returns to, and the article.
    pub(super) returning: Option<(String, ItemId)>,
}

/// The search bar of the list's header: what it says reaches the list as its
/// own messages.
pub fn search_bar(sender: &ComponentSender<List>) -> relm4::Controller<search::SearchBar> {
    use relm4::Component;
    search::SearchBar::builder()
        .launch(search::Init)
        .forward(sender.input_sender(), |output| match output {
            search::Output::Typing => Input::Finding(Message::Typing),
            search::Output::Query(text) => Input::Query(text),
            search::Output::Open(open) => Input::SearchOpen(open),
            search::Output::Down => Input::Finding(Message::Take),
        })
}

impl Finding {
    pub fn new(context: &Context, sender: &ComponentSender<List>) -> Self {
        // The view outlives the screen by a moment: nobody is left to tell
        // then.
        let wiring = |make: fn() -> Message| {
            let input = sender.input_sender().clone();
            Box::new(move || {
                let _ = input.send(Input::Finding(make()));
            }) as Box<dyn Fn()>
        };
        let rows = Rows::new(
            Context::alongside(context, INBOX),
            Callbacks {
                chosen: wiring(|| Message::Chosen),
                activated: {
                    let input = sender.input_sender().clone();
                    Box::new(move |position| {
                        let _ = input.send(Input::Finding(Message::Activate(position)));
                    })
                },
                end: wiring(|| Message::End),
                up: wiring(|| Message::GiveUp),
                active: wiring(|| Message::Refresh),
                near_end: wiring(|| Message::More),
                // A result goes to a folder as a row of the section does.
                dragging: {
                    let input = sender.input_sender().clone();
                    Box::new(move |item| {
                        let _ = input.send(Input::Dragging(item));
                    })
                },
            },
        );
        rows.set_label(&gettext("Search Results"));
        let none = adw::Bin::new();
        let page = gtk::Stack::builder().vexpand(true).build();
        page.add_named(&rows.scroll, Some(ROWS));
        page.add_named(&none, Some(NONE));
        // Esc, from anywhere in the results: closes the search.
        let keys = gtk::EventControllerKey::new();
        let input = sender.input_sender().clone();
        keys.connect_key_pressed(move |_, key, _, state| {
            let plain = state.is_empty();
            if plain && key == gtk::gdk::Key::Escape {
                let _ = input.send(Input::Finding(Message::Close));
                return gtk::glib::Propagation::Stop;
            }
            gtk::glib::Propagation::Proceed
        });
        page.add_controller(keys);
        Self {
            guest: None,
            page,
            none,
            rows,
            latest: Latest::default(),
            coming: None,
            asking: None,
            pages: Latest::default(),
            paging: None,
            refresh: Refresh::default(),
            found: None,
            said: false,
            returning: None,
        }
    }

    /// Whether the results are what the pane shows.
    pub fn showing(&self) -> bool {
        self.found.is_some()
    }

    /// The count under the title while the results are on screen: nothing at
    /// zero.
    pub fn subtitle(&self) -> String {
        let Some(found) = self.found.as_ref() else {
            return String::new();
        };
        let count = u32::try_from(found.total.saturating_sub(found.lost)).unwrap_or(u32::MAX);
        if count == 0 {
            return String::new();
        }
        ngettext("{} article", "{} articles", count).replace("{}", &count.to_string())
    }

    /// Whether the window shows an article that the person chose among the
    /// results.
    pub fn told_open(&self) -> bool {
        self.found
            .as_ref()
            .is_some_and(|found| found.told.is_some())
            || self.guest.is_some()
    }

    /// The selection is not drawn in the narrow arrangement.
    pub fn set_narrow(&self, narrow: bool) {
        self.rows.set_narrow(narrow);
    }

    /// The dates are read again.
    pub fn refresh_visible(&self) {
        self.rows.refresh_visible();
    }

    /// Copies from the section's rows what the results share with them: the
    /// account and the clock.
    pub fn mirror(&self, section: &Context) {
        let mine = self.rows.context();
        let changed = mine.connected.get() != section.connected.get();
        mine.connected.set(section.connected.get());
        mine.clock.set(section.clock.get());
        if changed {
            self.rows.refresh_visible();
        }
    }

    /// Drops the question that is on its way. The results on screen stay, until
    /// the ones of the next text come.
    fn forget_the_question(&mut self) {
        self.latest.cancel();
        self.asking = None;
        self.coming = None;
    }

    /// Whether the chosen result is one of `leaving`.
    fn choice_leaves(&self, leaving: &[ItemId]) -> bool {
        self.rows
            .selected_id()
            .is_some_and(|chosen| leaving.contains(&chosen))
    }

    /// Who takes the choice when the chosen result is one of `leaving`: the
    /// next one that stays, or the one before.
    fn heir(&self, leaving: &[ItemId]) -> Option<ItemId> {
        let at = self.position_of(self.rows.selected_id()?)?;
        let held = &self.found.as_ref()?.held;
        let stays = |row: &&Row| !leaving.contains(&row.item.id);
        held[at..]
            .iter()
            .find(stays)
            .or_else(|| held[..at].iter().rev().find(stays))
            .map(|row| row.item.id)
    }

    /// Drops what is on its way and what is held: the search is over.
    fn clear(&mut self) {
        self.forget_the_question();
        self.pages.cancel();
        self.paging = None;
        self.refresh.reset();
        self.found = None;
        self.rows.clear();
    }

    /// What the page shows: the results, or that there are none.
    fn sync(&self) {
        let Some(found) = &self.found else { return };
        let none = found.held.is_empty() && found.next >= found.total;
        if none {
            self.none.set_child(Some(&no_results(found.whole)));
        }
        self.page
            .set_visible_child_name(if none { NONE } else { ROWS });
    }

    /// The article asked for is held, and where.
    fn position_of(&self, item: ItemId) -> Option<usize> {
        self.found
            .as_ref()?
            .held
            .iter()
            .position(|row| row.item.id == item)
    }
}

fn open_item(row: &Row) -> OpenItem {
    OpenItem {
        id: row.item.id,
        archived: row.item.archived,
        liked: row.item.liked,
    }
}

/// "No Results Found", with what to do next: from Inbox the whole library was
/// looked through, from another section there is a wider place.
fn no_results(whole: bool) -> adw::StatusPage {
    let description = if whole {
        gettext("Try a different search.")
    } else {
        gettext("Try a different search, or look in all of To Read from Inbox.")
    };
    adw::StatusPage::builder()
        .icon_name("edit-find-symbolic")
        .title(gettext("No Results Found"))
        .description(description)
        .css_classes(["compact", "list-empty"])
        .vexpand(true)
        .build()
}

/// What a search covers from the section on screen.
fn scope_of(view: View) -> (Scope, bool) {
    if view == INBOX {
        (Scope::Library, true)
    } else {
        (Scope::Section(view), false)
    }
}

impl List {
    /// The title of the header: "Search Results" while the results are on
    /// screen.
    pub(super) fn title(&self) -> String {
        if self.area != Area::ToRead {
            // The page that says what comes later is of the area, and not of
            // the section that To Read was in.
            area_title(self.area)
        } else if self.finding.showing() {
            gettext("Search Results")
        } else {
            self.name.clone()
        }
    }

    /// What the placeholder of the bar says it covers.
    pub(super) fn tell_scope(&self) {
        let words = if self.view == INBOX {
            gettext("Search To Read")
        } else {
            gettext("Search {}").replace("{}", &self.name)
        };
        self.search.emit(search::Input::Scope(words));
    }

    /// The text of the bar, after a pause. An empty one is no search.
    pub(super) fn query(&mut self, text: String, sender: &ComponentSender<Self>) {
        let wanted = (!text.trim().is_empty()).then_some(text);
        self.say_searching(wanted.clone(), sender);
        let Some(text) = wanted else {
            self.leave_results(sender, true);
            return;
        };
        if self.area != Area::ToRead {
            return;
        }
        let (scope, whole) = scope_of(self.view);
        let item = self
            .finding
            .returning
            .take_if(|(searched, _)| *searched == text)
            .map(|(_, item)| item);
        // The new question is asked before the old one is dropped: the core
        // makes the old one stale either way, and drops what it did not start.
        let ticket = self.finding.latest.ask();
        let answer = self.services.core.search(scope, text);
        self.finding.coming = Some(Coming {
            scope,
            whole,
            search: None,
            enter: false,
            item,
        });
        // The pages of the results on screen stop: the library has one thing
        // to do at a time.
        self.finding.pages.cancel();
        self.finding.paging = None;
        self.finding.asking = Some(ask_while_wanted(sender, async move {
            Input::Finding(Message::Answered(ticket, answer.await))
        }));
    }

    /// Tells the window what is searched for (it keeps it for the undo), and
    /// that the search ended: only when there was one, so that the entry saying
    /// "nothing" at the start is no news.
    pub(super) fn say_searching(&mut self, text: Option<String>, sender: &ComponentSender<Self>) {
        let now = text.is_some();
        if now || self.finding.said {
            let _ = sender.output(Output::Searching(text));
        }
        self.finding.said = now;
    }

    /// What the bar and the results say, in one place: the messages of the
    /// search that the list forwards here.
    pub(super) fn on_search(&mut self, message: Input, sender: &ComponentSender<Self>) {
        match message {
            Input::Action(Id::Search) if self.area != Area::ToRead => {}
            Input::Action(Id::Search) => self.search.emit(search::Input::Shortcut),
            Input::Query(text) => self.query(text, sender),
            Input::SearchOpen(open) => {
                if !open {
                    self.say_searching(None, sender);
                    self.leave_results(sender, true);
                }
            }
            Input::Finding(message) => self.on_finding(message, sender),
            Input::ReopenSearch => self.search.emit(search::Input::Open),
            Input::Search { text, item } => {
                self.finding.returning = item.map(|item| (text.clone(), item));
                self.search.emit(search::Input::Text(text));
            }
            _ => {}
        }
    }

    /// What the results say, and what the person does in them.
    pub(super) fn on_finding(&mut self, message: Message, sender: &ComponentSender<Self>) {
        match message {
            Message::Answered(ticket, answer) => self.answered(ticket, answer, sender),
            Message::First(ticket, answer) => self.first_page(ticket, answer, sender),
            Message::Page(ticket, start, answer) => self.paged(ticket, start, answer, sender),
            Message::Rows(question, answer) => self.rows_answered(&question, answer, sender),
            Message::Returned(item, answer) => self.returned(item, &answer, sender),
            Message::Chosen => self.result_chosen(sender),
            Message::Activate(position) => self.result_activated(position, sender),
            Message::More => {
                if self
                    .finding
                    .found
                    .as_ref()
                    .is_some_and(|found| !found.stopped)
                {
                    self.more(sender);
                }
            }
            Message::End => {
                if let Some(found) = self.finding.found.as_mut() {
                    found.pending = Some(Pending::Last);
                }
                self.resolve_pending(sender);
            }
            Message::GiveUp => {
                if let Some(found) = self.finding.found.as_mut() {
                    found.pending = None;
                }
            }
            Message::Refresh => self.finding.rows.refresh_visible(),
            Message::Take => match self.finding.coming.as_mut() {
                Some(coming) => coming.enter = true,
                None => {
                    let _ = self.finding.rows.give_focus();
                }
            },
            Message::Typing => self.finding.forget_the_question(),
            Message::Close => self.search.emit(search::Input::Close),
        }
    }

    fn answered(
        &mut self,
        ticket: Ticket,
        answer: Result<Option<Search>, FacadeError>,
        sender: &ComponentSender<Self>,
    ) {
        if !self.finding.latest.is_current(ticket) {
            return;
        }
        self.finding.asking = None;
        match answer {
            // A search that has nothing to look for, or that another asker
            // replaced: no results, and no "No Results Found" either. The
            // section is what the pane shows.
            Ok(None) => {
                self.finding.coming = None;
                self.leave_results(sender, true);
            }
            Err(error) => self.search_failed(&error, sender),
            Ok(Some(search)) => {
                let Some(coming) = self.finding.coming.as_mut() else {
                    return;
                };
                let total = search.count();
                if total == 0 {
                    coming.search = Some(search);
                    self.install(Vec::new(), sender);
                    return;
                }
                let ticket = self.finding.latest.ask();
                let page = self.services.core.search_page(search.clone(), 0, PAGE);
                coming.search = Some(search);
                self.finding.asking = Some(ask_while_wanted(sender, async move {
                    Input::Finding(Message::First(ticket, page.await))
                }));
            }
        }
    }

    fn first_page(
        &mut self,
        ticket: Ticket,
        answer: Result<Vec<Row>, FacadeError>,
        sender: &ComponentSender<Self>,
    ) {
        if !self.finding.latest.is_current(ticket) {
            return;
        }
        self.finding.asking = None;
        match answer {
            Ok(rows) => self.install(rows, sender),
            Err(error) => self.search_failed(&error, sender),
        }
    }

    /// The section is what the pane shows: results that were on screen are of
    /// another text.
    fn search_failed(&mut self, error: &FacadeError, sender: &ComponentSender<Self>) {
        self.finding.coming = None;
        self.leave_results(sender, true);
        self.services.toasts.error(error);
    }

    /// The first page of a new search is in: it takes the place of the results
    /// that were on screen, or of the section.
    fn install(&mut self, rows: Vec<Row>, sender: &ComponentSender<Self>) {
        let Some(Coming {
            scope,
            whole,
            search: Some(search),
            enter,
            item,
        }) = self.finding.coming.take()
        else {
            return;
        };
        let told = self
            .finding
            .found
            .as_ref()
            .map_or_else(|| self.shown(), |found| found.told);
        // The keyboard goes to the results that were waited for with Enter.
        let keyboard = enter && self.typing();
        self.finding.refresh.reset();
        self.finding.rows.clear();
        let context = self.finding.rows.context();
        context.names_place.set(whole);
        context.view.set(match scope {
            Scope::Library => INBOX,
            Scope::Section(view) => view,
        });
        let total = search.count();
        let ids = rows.iter().map(|row| row.item.id).collect();
        let changes = rows
            .iter()
            .enumerate()
            .map(|(at, row)| Change::Insert {
                at,
                row: row.clone(),
            })
            .collect();
        self.finding.rows.apply_all(changes);
        self.finding.found = Some(Found {
            search,
            whole,
            held: rows,
            ids,
            gone: BTreeSet::new(),
            returned: item,
            next: PAGE,
            total,
            lost: 0,
            stopped: false,
            pending: item.map(Pending::Item),
            told,
        });
        // The article that is open stays chosen, when it is among the results.
        if let Some(at) = told.and_then(|open| self.finding.position_of(open.id)) {
            self.finding.rows.select(at, true);
        }
        self.finding.sync();
        let words = match u32::try_from(total).unwrap_or(u32::MAX) {
            0 => gettext("No results"),
            count => ngettext("{} result", "{} results", count).replace("{}", &count.to_string()),
        };
        // As the entry: GTK drops what is said by a widget that no reader has
        // met, and the page of the results is not on screen yet.
        announce::say(
            self.search.model().entry(),
            &words,
            gtk::AccessibleAnnouncementPriority::Low,
        );
        if keyboard {
            // The page has to show before it can take the keyboard.
            self.sync_pages(sender);
            let _ = self.finding.rows.give_focus();
        }
        // A page of articles that all left since is not the end of the
        // results.
        self.fill_up(sender);
    }

    /// The next page, when the results hold nothing yet or the person is
    /// waiting for it.
    fn fill_up(&mut self, sender: &ComponentSender<Self>) {
        if self
            .finding
            .found
            .as_ref()
            .is_some_and(|found| found.held.is_empty())
        {
            self.more(sender);
        }
        self.resolve_pending(sender);
    }

    /// Asks for the next page of the results: one at a time.
    fn more(&mut self, sender: &ComponentSender<Self>) {
        let Some(found) = self.finding.found.as_ref() else {
            return;
        };
        if self.finding.paging.is_some() || found.next >= found.total {
            return;
        }
        let start = found.next;
        let ticket = self.finding.pages.ask();
        let page = self
            .services
            .core
            .search_page(found.search.clone(), start, PAGE);
        self.finding.paging = Some(ask_while_wanted(sender, async move {
            Input::Finding(Message::Page(ticket, start, page.await))
        }));
    }

    fn paged(
        &mut self,
        ticket: Ticket,
        start: usize,
        answer: Result<Vec<Row>, FacadeError>,
        sender: &ComponentSender<Self>,
    ) {
        if !self.finding.pages.is_current(ticket) {
            return;
        }
        self.finding.paging = None;
        let Some(found) = self.finding.found.as_mut() else {
            return;
        };
        match answer {
            Ok(rows) => {
                // The next page begins where this one did, plus a page: a
                // page that is short has lost articles, it is not the end.
                found.next = start + PAGE;
                // A page that works ends what the failed one began.
                found.stopped = false;
                let mut changes = Vec::new();
                for row in rows {
                    let item = row.item.id;
                    if found.gone.contains(&item) || !found.ids.insert(item) {
                        continue;
                    }
                    changes.push(Change::Insert {
                        at: found.held.len(),
                        row: row.clone(),
                    });
                    found.held.push(row);
                }
                let empty = changes.is_empty();
                self.finding.rows.apply_all(changes);
                self.finding.sync();
                if empty {
                    // Nothing came, and the results go on: ask again, or the
                    // view, which has not moved, would never ask.
                    self.more(sender);
                }
                self.resolve_pending(sender);
            }
            Err(error) => {
                found.stopped = true;
                found.pending = None;
                self.services.toasts.error(&error);
            }
        }
    }

    /// What was wanted down the list, as far as the results now allow.
    fn resolve_pending(&mut self, sender: &ComponentSender<Self>) {
        let Some(found) = self.finding.found.as_mut() else {
            return;
        };
        let whole = found.next >= found.total && self.finding.paging.is_none();
        match found.pending {
            None => {}
            Some(Pending::Item(item)) => {
                let at = found.held.iter().position(|row| row.item.id == item);
                match at {
                    Some(at) => {
                        found.pending = None;
                        self.finding.rows.select(at, true);
                        self.result_chosen(sender);
                    }
                    None if !whole => self.more(sender),
                    None => {
                        found.pending = None;
                        // It was open over the results without being one of
                        // them. If it still is, it stays; if not, the section
                        // has it, as in `select_among_results`.
                        if found.told.map(|open| open.id) != Some(item) {
                            self.select_from_outside(item, sender);
                        }
                    }
                }
            }
            Some(Pending::After(item)) => {
                let at = found.held.iter().position(|row| row.item.id == item);
                match at {
                    Some(at) if at + 1 < found.held.len() => {
                        found.pending = None;
                        self.finding.rows.choose(at + 1);
                    }
                    Some(_) if !whole => self.more(sender),
                    _ => found.pending = None,
                }
            }
            Some(Pending::Last) => {
                if whole {
                    found.pending = None;
                    if let Some(at) = self.finding.rows.last_position() {
                        self.finding.rows.choose(at);
                    }
                } else {
                    self.more(sender);
                }
            }
        }
    }

    /// Whether the keyboard is in the search entry: the person is typing.
    pub(super) fn typing(&self) -> bool {
        let bar = self.search.widget();
        bar.root()
            .and_then(|root| root.focus())
            .is_some_and(|now| now.is_ancestor(bar))
    }

    /// The view chooses at once and tells later: what was chosen in the
    /// section, or among the results, is heard before anything else that is
    /// waiting.
    pub(super) fn hear_choices(&mut self, sender: &ComponentSender<Self>) {
        self.chosen(sender);
        if self.finding.showing() {
            self.result_chosen(sender);
        }
    }

    /// The dates are read again, in the section and in the results.
    pub(super) fn refresh_rows(&self) {
        self.rows.refresh_visible();
        self.finding.refresh_visible();
    }

    /// J and K in the results.
    pub(super) fn step_result(&mut self, delta: isize, sender: &ComponentSender<Self>) {
        let Some(found) = self.finding.found.as_mut() else {
            return;
        };
        let Some(at) = self.finding.rows.selected() else {
            if !found.held.is_empty() {
                self.finding.rows.choose(0);
            }
            return;
        };
        let typing = self.typing();
        let Some(found) = self.finding.found.as_mut() else {
            return;
        };
        let choose = |at: usize| {
            if typing {
                self.finding.rows.select(at, true);
                self.finding.rows.by_the_person();
            } else {
                self.finding.rows.choose(at);
            }
        };
        if delta > 0 {
            if at + 1 < found.held.len() {
                choose(at + 1);
            } else if let Some(row) = found.held.get(at) {
                found.pending = Some(Pending::After(row.item.id));
                self.resolve_pending(sender);
            }
        } else if let Some(before) = at.checked_sub(1) {
            choose(before);
        }
    }

    /// The person chose a result: the window is told, once for each choice.
    fn result_chosen(&mut self, sender: &ComponentSender<Self>) {
        // Asked also when nothing is told, as in the section (`List::chosen`).
        let by_itself = self.finding.rows.take_by_itself();
        let Some(item) = self.finding.rows.selected_id() else {
            return;
        };
        let Some(found) = self.finding.found.as_mut() else {
            return;
        };
        if found.told.map(|open| open.id) == Some(item) {
            return;
        }
        found.pending = found
            .pending
            .filter(|pending| matches!(pending, Pending::Last));
        found.told = found
            .held
            .iter()
            .find(|row| row.item.id == item)
            .map(open_item);
        self.chooser = if by_itself {
            Chooser::List
        } else {
            Chooser::Person
        };
        let _ = sender.output(Output::Selected(found.told));
    }

    fn result_activated(&mut self, position: u32, sender: &ComponentSender<Self>) {
        let Some(id) = self
            .finding
            .found
            .as_ref()
            .and_then(|found| found.held.get(usize::try_from(position).ok()?))
            .map(|row| row.item.id)
        else {
            return;
        };
        // Activating a row chooses it first: Enter on a row that has the
        // keyboard and is not the chosen one.
        if self.finding.rows.selected_id() != Some(id) {
            if let Ok(at) = usize::try_from(position) {
                self.finding.rows.select(at, false);
                self.finding.rows.by_the_person();
            }
            self.result_chosen(sender);
        }
        let _ = sender.output(Output::Activated(id));
    }

    /// An article that arrives from outside while the results are on screen
    /// (an undo, the button of a toast): chosen among them if it is one of
    /// them; otherwise the search ends and the section has it. `true` when the
    /// results took it.
    pub(super) fn select_among_results(
        &mut self,
        item: ItemId,
        sender: &ComponentSender<Self>,
    ) -> bool {
        if !self.finding.showing() {
            return false;
        }
        if let Some(at) = self.finding.position_of(item) {
            self.finding.rows.select(at, true);
            self.result_chosen(sender);
            return true;
        }
        self.search.emit(search::Input::Close);
        self.leave_results(sender, true);
        false
    }

    /// The core spoke: what the results hold is kept true as far as the rules
    /// above say, and no further.
    pub(super) fn finding_on_core(&mut self, event: &Event, sender: &ComponentSender<Self>) {
        let Some(found) = self.finding.found.as_mut() else {
            self.guest_on_core(event, sender);
            return;
        };
        match event {
            Event::Articles(Articles::Changed { items }) => {
                let held = items
                    .iter()
                    .copied()
                    .filter(|item| found.ids.contains(item))
                    .collect();
                self.ask_rows(held, sender);
            }
            Event::Downloaded {
                item,
                came: Came::Text,
            } => {
                let held = if found.ids.contains(item) {
                    vec![*item]
                } else {
                    Vec::new()
                };
                self.ask_rows(held, sender);
            }
            Event::Downloaded {
                item,
                came: Came::Images,
            } => {
                if let Some(at) = self.finding.position_of(*item) {
                    self.finding.rows.retry_thumbnail(at);
                }
            }
            Event::Articles(Articles::Removed { items }) => {
                // The article that an undo brought back stays until the core
                // says that it is gone.
                let returned = found.returned.filter(|item| items.contains(item));
                if let Some(item) = returned {
                    let answer = self.services.core.item(item);
                    ask(sender, async move {
                        Input::Finding(Message::Returned(item, answer.await.map(|_| ())))
                    });
                }
                let items: Vec<ItemId> = items
                    .iter()
                    .copied()
                    .filter(|item| Some(*item) != returned)
                    .collect();
                self.results_removed(&items, sender);
            }
            _ => {}
        }
    }

    /// The core answered whether the article that an undo brought back is
    /// there: if it is not, it was deleted again, and it goes.
    fn returned(
        &mut self,
        item: ItemId,
        answer: &Result<(), FacadeError>,
        sender: &ComponentSender<Self>,
    ) {
        let Some(found) = self.finding.found.as_mut() else {
            return;
        };
        if found.returned != Some(item) {
            return;
        }
        // An answer that is not "it is here" is not a reason to keep what the
        // news said was deleted.
        if answer.is_err() {
            found.returned = None;
            self.results_removed(&[item], sender);
        }
    }

    /// These articles were deleted: the results lose them, and the choice goes
    /// to the next one when it was one of them.
    fn results_removed(&mut self, items: &[ItemId], sender: &ComponentSender<Self>) {
        if items.is_empty() {
            return;
        }
        let leaves = self.finding.choice_leaves(items);
        let heir = self.finding.heir(items);
        let seen = self.finding.rows.selected_is_seen();
        if leaves {
            self.finding.rows.save_focus(items);
        }
        self.finding.refresh.removed(items);
        let Some(found) = self.finding.found.as_mut() else {
            return;
        };
        let mut changes = Vec::new();
        for item in items {
            found.gone.insert(*item);
            if found.ids.remove(item) {
                if let Some(at) = found.held.iter().position(|row| row.item.id == *item) {
                    found.held.remove(at);
                    found.lost += 1;
                    changes.push(Change::Remove { at, item: *item });
                }
            }
        }
        self.finding.rows.apply_all(changes);
        if leaves {
            match heir.and_then(|item| self.finding.position_of(item)) {
                Some(at) => self.finding.rows.select(at, seen),
                None => self.finding.rows.unselect(),
            }
            self.result_chosen(sender);
        }
        self.finding.sync();
        // What the reader shows was deleted, and no result took its place.
        if let Some(found) = self.finding.found.as_mut() {
            if found
                .told
                .take_if(|open| items.contains(&open.id))
                .is_some()
            {
                let _ = sender.output(Output::Selected(None));
            }
        }
    }

    fn ask_rows(&mut self, items: Vec<ItemId>, sender: &ComponentSender<Self>) {
        if items.is_empty() {
            return;
        }
        if let Some(question) = self.finding.refresh.changed(items) {
            self.run_question(question, sender);
        }
    }

    fn run_question(&self, question: Question, sender: &ComponentSender<Self>) {
        let answer = self.services.core.rows(question.items.clone());
        ask(sender, async move {
            Input::Finding(Message::Rows(question, answer.await))
        });
    }

    fn rows_answered(
        &mut self,
        question: &Question,
        answer: Result<Vec<Row>, FacadeError>,
        sender: &ComponentSender<Self>,
    ) {
        match answer {
            Ok(rows) => {
                let answered = self.finding.refresh.answered(question.ticket, rows);
                let Some(found) = self.finding.found.as_mut() else {
                    if let Some(guest) = self.finding.guest.as_mut() {
                        let read = guest.open;
                        let mut news = answered.apply.iter().map(open_item);
                        if let Some(now) = news.find(|now| now.id == read.id && *now != read) {
                            guest.open = now;
                            let _ = sender.output(Output::Updated(now));
                        }
                    }
                    if let Some(next) = answered.next {
                        self.run_question(next, sender);
                    }
                    return;
                };
                let mut changes = Vec::new();
                for row in answered.apply {
                    let Some(at) = found
                        .held
                        .iter()
                        .position(|held| held.item.id == row.item.id)
                    else {
                        continue;
                    };
                    if found.held[at] != row {
                        found.held[at] = row.clone();
                        changes.push(Change::Update {
                            at,
                            row: row.clone(),
                        });
                    }
                    // The article that is open changed under the reader.
                    if found.told.is_some_and(|open| open.id == row.item.id) {
                        let now = open_item(&row);
                        if found.told != Some(now) {
                            found.told = Some(now);
                            let _ = sender.output(Output::Updated(now));
                        }
                    }
                }
                self.finding.rows.apply_all(changes);
                if let Some(next) = answered.next {
                    self.run_question(next, sender);
                }
            }
            Err(error) => {
                // Not applied, and not asked again: the rows are what they
                // were until the next search.
                if self.finding.refresh.is_current(question.ticket) {
                    self.finding.refresh.reset();
                    self.services.toasts.error(&error);
                }
            }
        }
    }

    /// Closes the bar, with the text in it, and the results.
    pub(super) fn close_search(&mut self, sender: &ComponentSender<Self>, tell: bool) {
        self.search.emit(search::Input::Close);
        self.leave_results(sender, tell);
    }

    /// What the window shows while no results are on screen.
    fn shown(&self) -> Option<OpenItem> {
        self.finding
            .guest
            .as_ref()
            .map(|guest| guest.open)
            .or(self.open)
    }

    /// The search ended, and `read` is open: it stays.
    fn keep_reading(&mut self, read: OpenItem, sender: &ComponentSender<Self>) {
        // What the section waited for is older than what the person opened.
        self.wanted = None;
        self.brought_back = None;
        if let Some(at) = self.position_of(read.id) {
            // One of the rows of the section: it is the chosen one now, and the
            // window is told only of what changed in it.
            self.finding.guest = None;
            self.reported = Some(read.id);
            self.listing.select(Some(read.id));
            self.open = self.open_item(read.id);
            self.rows.select(at, false);
            if let Some(now) = self.open.filter(|now| *now != read) {
                let _ = sender.output(Output::Updated(now));
            }
            return;
        }
        let before = self.finding.guest.take().and_then(|guest| guest.instead_of);
        self.finding.guest = Some(Guest {
            open: read,
            instead_of: self.reported.take().or(before),
        });
        self.open = None;
        self.listing.select(None);
        self.rows.unselect();
    }

    /// The article that the reader shows may come to the section while it is
    /// open (it is moved there, or its page comes): its row is marked then.
    pub(super) fn mark_the_guest(&mut self, sender: &ComponentSender<Self>) {
        let open = self.finding.guest.as_ref().map(|guest| guest.open);
        if let Some(open) = open.filter(|_| !self.finding.showing()) {
            if self.position_of(open.id).is_some() {
                self.keep_reading(open, sender);
            }
        }
    }

    /// The row that the keyboard goes on from when none is chosen, because what
    /// is open is not in the section.
    pub(super) fn row_to_go_on_from(&self) -> Option<usize> {
        let before = self.finding.guest.as_ref()?.instead_of?;
        self.position_of(before)
    }

    /// The core spoke of the article that the reader shows and the section
    /// does not have: its buttons follow it, and when it is deleted the
    /// section's choice comes back.
    fn guest_on_core(&mut self, event: &Event, sender: &ComponentSender<Self>) {
        let Some(open) = self.finding.guest.as_ref().map(|guest| guest.open.id) else {
            return;
        };
        match event {
            Event::Articles(Articles::Changed { items }) if items.contains(&open) => {
                self.ask_rows(vec![open], sender);
            }
            Event::Articles(Articles::Removed { items }) if items.contains(&open) => {
                let at = self.row_to_go_on_from();
                self.finding.guest = None;
                match at {
                    Some(at) => self.rows.select(at, false),
                    None => {
                        let _ = sender.output(Output::Selected(None));
                    }
                }
            }
            _ => {}
        }
    }

    /// The search is over, or has nothing to show: the section is the pane
    /// again. With `tell`, the article that is open stays open.
    pub(super) fn leave_results(&mut self, sender: &ComponentSender<Self>, tell: bool) {
        let told = self.finding.found.as_ref().map(|found| found.told);
        // The section shows before the results go: the keyboard that is in them
        // goes back with the page to the row where it was, and not, with a row
        // that is gone, to a button of the header.
        self.finding.found = None;
        self.sync_pages(sender);
        self.finding.clear();
        let Some(told) = told else { return };
        if !tell {
            return;
        }
        match told {
            None if self.open.is_some() => {
                let _ = sender.output(Output::Selected(self.open));
            }
            None => {}
            Some(read) => self.keep_reading(read, sender),
        }
    }
}
