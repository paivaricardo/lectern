// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The Move to Folder… popover (`shell.md`, "Folders"; the mockup's
//! `popover=folder-popover`): Inbox, and the folders that can take the
//! article, with the one it is in checked, and a line below that says why
//! some are not there. With more than eight folders a search is at the top.
//!
//! - **It asks the core each time it opens** (`move_choices`): what can take
//!   the article changes with the article and with the folders.
//! - **A choice closes it at once**, and the toast comes with the core's answer
//!   (`Article moved to Long Reads`, with Undo). The place where the article
//!   already is changes nothing and says nothing.
//! - **An event while it is open** (a folder renamed on the phone, another one
//!   made) makes the list again, and the focus, the text of the search and the
//!   scroll stay where they were. If the article is gone, the popover closes.
//! - Names come from outside: labels, never markup.

use lectern_core::facade::events::Articles;
use lectern_core::facade::row::MoveChoices;
use lectern_core::facade::{Event, FacadeError};
use lectern_core::library::LibraryError;
use std::cell::Cell;

use relm4::gtk::glib;
use relm4::{adw, gtk, ComponentParts, ComponentSender, SimpleComponent};

use adw::prelude::*;

use super::choices::{self, Choice, Shape};
use super::{tell_move, words, Private};
use crate::actions::catalog::Id;
use crate::contract::{Destination, ItemId, Services, UndoId};
use crate::core::latest::{Latest, Ticket};
use crate::core::{ask, ask_while_wanted, listen, Wanted};

/// How tall the list may grow before it scrolls: eight lines of 32 px.
const MAX_LIST_HEIGHT: i32 = 8 * 32;

/// Why the choices were asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// The popover was asked to open: it opens with the answer.
    Opening,
    /// Something changed while it is open: it is made again.
    Changed,
}

/// The Move to Folder… popover.
pub struct MoveToFolder {
    services: Services,
    item: Option<ItemId>,
    parts: Parts,
    /// The lines on screen, in order: what a row's index looks up.
    lines: Vec<Choice>,
    asks: Latest,
    /// The question to the core, while it is asked: dropped, it is given up.
    wanted: Option<Wanted>,
    /// Who had the keyboard when it was asked to open, to give it back when
    /// it closes (GTK leaves it on the button it hangs from, or nowhere).
    came_from: Option<glib::WeakRef<gtk::Widget>>,
}

/// The widgets that change.
struct Parts {
    popover: gtk::Popover,
    search: gtk::SearchEntry,
    scroller: gtk::ScrolledWindow,
    list: gtk::ListBox,
    nothing: gtk::Label,
    hint: gtk::Label,
    /// The line that Enter chooses, while the search is there.
    reach: Cell<Option<usize>>,
}

/// The class of the line that Enter chooses.
const REACH: &str = "folders-reach";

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

    // What follows is this screen's own wiring: nobody outside sends it.
    /// What the core says.
    Core(Event),
    /// Where the article can go, for the question with this ticket.
    Choices(Ticket, Why, Result<Private<MoveChoices>, FacadeError>),
    /// The person chose the line at this place.
    Picked(usize),
    /// The text of the search changed.
    Searched,
    /// Enter in the search: the line that is selected, or the first.
    Entered,
    /// The arrows in the search walk the lines that are left.
    Walked(i32),
    /// The popover closed, however it did.
    Closed,
    /// The core's answer to the move, with the name of the folder.
    Moved(
        Private<Option<String>>,
        Destination,
        Result<Option<UndoId>, FacadeError>,
    ),
}

#[cfg(test)]
impl MoveToFolder {
    /// The article that the popover would move, for the tests of the actions.
    pub(crate) fn item(&self) -> Option<ItemId> {
        self.item
    }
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
        sender: ComponentSender<Self>,
    ) -> ComponentParts<Self> {
        listen(&init.services.core, &sender, MoveInput::Core);
        let parts = Parts::build(&root, &sender);
        let model = Self {
            services: init.services,
            item: None,
            parts,
            lines: Vec::new(),
            asks: Latest::default(),
            wanted: None,
            came_from: None,
        };
        let widgets = view_output!();
        ComponentParts { model, widgets }
    }

    fn update(&mut self, message: Self::Input, sender: ComponentSender<Self>) {
        match message {
            MoveInput::Item(item) => {
                if self.item != item {
                    self.item = item;
                    // What was asked is about another article, and so are the
                    // lines: a choice that is in the queue already is not for
                    // the new one.
                    self.lines.clear();
                    self.wanted = None;
                    self.asks.cancel();
                    self.parts.popover.popdown();
                }
            }
            MoveInput::Action(Id::MoveToFolder) => {
                self.remember_the_keyboard();
                self.ask(Why::Opening, &sender);
            }
            MoveInput::Action(_) => {}
            MoveInput::Core(event) => {
                if self.parts.popover.is_visible() && self.concerns(&event) {
                    self.ask(Why::Changed, &sender);
                }
            }
            MoveInput::Choices(ticket, why, answer) => {
                if self.asks.is_current(ticket) {
                    self.wanted = None;
                    self.answered(why, answer);
                }
            }
            MoveInput::Picked(at) => self.pick(at, &sender),
            MoveInput::Searched => self.parts.filter(&self.lines),
            MoveInput::Entered => {
                if let Some(at) = self.parts.chosen() {
                    self.pick(at, &sender);
                }
            }
            MoveInput::Walked(by) => self.parts.walk(by),
            MoveInput::Closed => {
                self.wanted = None;
                self.asks.cancel();
                // The next opening starts with the whole list.
                self.parts.search.set_text("");
                self.give_back_the_keyboard();
            }
            MoveInput::Moved(Private(name), to, answer) => {
                tell_move(&self.services.toasts, to, name.as_deref(), answer);
            }
        }
    }
}

impl MoveToFolder {
    /// Takes note of who has the keyboard, unless the popover is open and it
    /// is in it.
    fn remember_the_keyboard(&mut self) {
        if self.parts.popover.is_visible() {
            return;
        }
        let focus = self
            .parts
            .popover
            .parent()
            .and_then(|button| button.root())
            .and_then(|root| root.focus());
        self.came_from = focus.map(|focus| focus.downgrade());
    }

    /// GTK leaves the keyboard on the button the popover hangs from when it
    /// closes, or nowhere. If that is where it is, it goes back to who had it
    /// before (a line of the list, the article): the arrows keep working.
    fn give_back_the_keyboard(&mut self) {
        let Some(widget) = self.came_from.take().and_then(|from| from.upgrade()) else {
            return;
        };
        let Some(button) = self.parts.popover.parent() else {
            return;
        };
        let focus = button.root().and_then(|root| root.focus());
        let lost = focus.is_none_or(|focus| focus.is_ancestor(&button) || focus == button);
        if lost {
            // A widget that is gone or hidden takes nothing: the call is a no-op.
            widget.grab_focus();
        }
    }

    /// Whether an event is about what the popover lists: the folders, or the
    /// article that is being moved.
    fn concerns(&self, event: &Event) -> bool {
        match event {
            Event::Reload | Event::Folders | Event::Articles(Articles::Unknown) => true,
            Event::Articles(Articles::Changed { items } | Articles::Removed { items }) => {
                self.item.is_some_and(|item| items.contains(&item))
            }
            _ => false,
        }
    }

    fn ask(&mut self, why: Why, sender: &ComponentSender<Self>) {
        let Some(item) = self.item else {
            return;
        };
        let ticket = self.asks.ask();
        let answer = self.services.core.move_choices(item);
        self.wanted = Some(ask_while_wanted(sender, async move {
            MoveInput::Choices(ticket, why, answer.await.map(Private))
        }));
    }

    fn answered(&mut self, why: Why, answer: Result<Private<MoveChoices>, FacadeError>) {
        match (why, answer) {
            (Why::Opening, Ok(Private(choices))) => {
                self.show(&choices);
                self.parts.popover.popup();
                self.parts.focus_start(&self.lines);
            }
            (Why::Opening, Err(error)) => self.services.toasts.error(&error),
            (Why::Changed, Ok(Private(choices))) => {
                if self.parts.popover.is_visible() {
                    self.refresh(&choices);
                }
            }
            // The article is gone while the popover is open: there is nothing
            // to move. Any other failure leaves what is shown: the next event
            // asks again.
            (Why::Changed, Err(FacadeError::Library(LibraryError::NotFound))) => {
                self.parts.popover.popdown();
            }
            (Why::Changed, Err(_)) => {}
        }
    }

    /// Puts the list of `choices` in the popover.
    fn show(&mut self, choices: &MoveChoices) {
        let shape = choices::shape(choices, &words::inbox());
        self.lines.clone_from(&shape.choices);
        self.parts.fill(&shape);
    }

    /// The list again, with the focus, the selection, the text of the search
    /// and the scroll where they were.
    fn refresh(&mut self, choices: &MoveChoices) {
        let focused = self.parts.focused(&self.lines);
        let selected = self.parts.reached(&self.lines);
        let scrolled = self.parts.scroller.vadjustment().value();
        self.show(choices);
        self.parts.settle(&self.lines, focused, selected, scrolled);
    }

    fn pick(&mut self, at: usize, sender: &ComponentSender<Self>) {
        let (Some(item), Some(choice)) = (self.item, self.lines.get(at).cloned()) else {
            return;
        };
        // Closed at once: the core answers when it has moved the article. One
        // opening is one choice, so a second Enter finds no line.
        self.lines.clear();
        self.parts.popover.popdown();
        if choice.here {
            return;
        }
        let name = matches!(choice.to, Destination::Folder(_)).then_some(choice.title);
        let task = self.services.core.move_to(item, choice.to);
        ask(sender, async move {
            MoveInput::Moved(Private(name), choice.to, task.await)
        });
    }
}

impl Parts {
    fn build(popover: &gtk::Popover, sender: &ComponentSender<MoveToFolder>) -> Self {
        let heading = gtk::Label::builder()
            .label(words::move_title())
            .xalign(0.0)
            .css_classes(["folders-heading"])
            .build();
        // The popover is a dialog of its own, named by its heading.
        popover.update_property(&[gtk::accessible::Property::Label(&words::move_title())]);

        let search = gtk::SearchEntry::builder()
            .placeholder_text(words::search_placeholder())
            .visible(false)
            .css_classes(["folders-search"])
            .build();
        search.update_property(&[gtk::accessible::Property::Label(
            &words::search_placeholder(),
        )]);

        // Nothing is selected in the list: the line that Enter chooses has a
        // class of its own (`reach`), so that the "selected" of a screen
        // reader is left to the check.
        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["folders-choices"])
            .build();
        let scroller = gtk::ScrolledWindow::builder()
            .child(&list)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .max_content_height(MAX_LIST_HEIGHT)
            .build();

        let nothing = gtk::Label::builder()
            .label(words::nothing_found())
            .visible(false)
            .css_classes(["folders-note", "dim-label"])
            .build();
        let hint = gtk::Label::builder()
            .label(words::why_left_out())
            .visible(false)
            .wrap(true)
            .xalign(0.0)
            .max_width_chars(30)
            .css_classes(["folders-hint", "dim-label"])
            .build();

        let held = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .build();
        held.append(&heading);
        held.append(&search);
        held.append(&scroller);
        held.append(&nothing);
        held.append(&hint);
        popover.set_child(Some(&held));
        popover.add_css_class("folders-move");

        // A signal can come after the screen is gone: the sender is not asked.
        let input = sender.input_sender().clone();
        list.connect_row_activated({
            let input = input.clone();
            move |_, row| {
                if let Ok(at) = usize::try_from(row.index()) {
                    let _ = input.send(MoveInput::Picked(at));
                }
            }
        });
        // At each key, not after the search's own delay: Enter right after a
        // key must choose from what that key left.
        search.connect_changed({
            let input = input.clone();
            move |_| {
                let _ = input.send(MoveInput::Searched);
            }
        });
        search.connect_activate({
            let input = input.clone();
            move |_| {
                let _ = input.send(MoveInput::Entered);
            }
        });
        search.connect_next_match({
            let input = input.clone();
            move |_| {
                let _ = input.send(MoveInput::Walked(1));
            }
        });
        search.connect_previous_match({
            let input = input.clone();
            move |_| {
                let _ = input.send(MoveInput::Walked(-1));
            }
        });
        popover.connect_closed({
            move |_| {
                let _ = input.send(MoveInput::Closed);
            }
        });

        Self {
            popover: popover.clone(),
            search,
            scroller,
            list,
            nothing,
            hint,
            reach: Cell::new(None),
        }
    }

    /// The lines of `shape`, as rows. The search text is kept: a refresh makes
    /// the rows again, and the filter is applied to the new ones.
    fn fill(&self, shape: &Shape) {
        self.list.remove_all();
        self.reach.set(None);
        for choice in &shape.choices {
            let row = row_of(choice);
            self.list.append(&row);
            // After it is in the list, which sets the state of its own.
            if choice.here {
                row.update_state(&[gtk::accessible::State::Selected(Some(true))]);
            }
        }
        self.search.set_visible(shape.search);
        if !shape.search {
            self.search.set_text("");
        }
        self.hint.set_visible(shape.left_out);
        self.filter(&shape.choices);
    }

    /// Hides the rows that the search does not keep, and reaches the first
    /// that stays, so that Enter has something to choose.
    fn filter(&self, lines: &[Choice]) {
        let typed = self.search.text();
        let mut first = None;
        for (at, choice) in lines.iter().enumerate() {
            let shown = choices::matches(&choice.title, &typed);
            if let Some(row) = self.row(at) {
                row.set_visible(shown);
                if shown && first.is_none() {
                    first = Some(at);
                }
            }
        }
        self.nothing
            .set_visible(first.is_none() && !lines.is_empty());
        self.scroller
            .set_visible(first.is_some() || lines.is_empty());
        // With nothing typed there is nothing to choose: Enter would send the
        // article to Inbox, the first line.
        self.reach_line(first.filter(|_| !typed.trim().is_empty()));
    }

    /// Marks the line that Enter chooses, and no other.
    fn reach_line(&self, at: Option<usize>) {
        if let Some(was) = self.reach.replace(at).and_then(|was| self.row(was)) {
            was.remove_css_class(REACH);
        }
        if let Some(row) = at.and_then(|at| self.row(at)) {
            row.add_css_class(REACH);
        }
    }

    fn row(&self, at: usize) -> Option<gtk::ListBoxRow> {
        self.list.row_at_index(i32::try_from(at).ok()?)
    }

    /// The line that Enter chooses: the one reached, which is the first that
    /// the search keeps until the arrows walk.
    fn chosen(&self) -> Option<usize> {
        self.reach
            .get()
            .filter(|&at| self.row(at).is_some_and(|row| row.is_visible()))
    }

    /// The places of the lines that the search keeps.
    fn visible_lines(&self) -> Vec<usize> {
        (0..)
            .map_while(|at| self.row(at).map(|row| (at, row.is_visible())))
            .filter_map(|(at, shown)| shown.then_some(at))
            .collect()
    }

    /// The arrows of the search move the reach over the lines that stay.
    fn walk(&self, by: i32) {
        let lines = self.visible_lines();
        let Some(&last) = lines.last() else {
            return;
        };
        let now = self
            .reach
            .get()
            .and_then(|at| lines.iter().position(|&line| line == at));
        let to = match (now, by.signum()) {
            (None, 1) => 0,
            (None, _) => lines.len() - 1,
            (Some(at), 1) => (at + 1).min(lines.len() - 1),
            (Some(at), _) => at.saturating_sub(1),
        };
        let _ = last;
        self.reach_line(Some(lines[to]));
        // The focus stays in the field, where the person types.
        if let Some(row) = self.row(lines[to]) {
            self.scroll_to(&row);
        }
    }

    /// Brings `row` into view when the list scrolls.
    fn scroll_to(&self, row: &gtk::ListBoxRow) {
        let adjustment = self.scroller.vadjustment();
        if let Some(bounds) = row.compute_bounds(&self.list) {
            let (top, bottom) = (
                f64::from(bounds.y()),
                f64::from(bounds.y() + bounds.height()),
            );
            if top < adjustment.value() {
                adjustment.set_value(top);
            } else if bottom > adjustment.value() + adjustment.page_size() {
                adjustment.set_value(bottom - adjustment.page_size());
            }
        }
    }

    /// Where the focus starts: the search when there is one, else the line
    /// where the article is, else the first.
    fn focus_start(&self, lines: &[Choice]) {
        if self.search.is_visible() {
            self.search.grab_focus();
            return;
        }
        let at = lines.iter().position(|choice| choice.here).unwrap_or(0);
        if let Some(row) = self.row(at) {
            row.grab_focus();
        }
    }

    /// The line that holds the focus, if one does.
    fn focused(&self, lines: &[Choice]) -> Option<(Destination, usize)> {
        let focus = self.popover.root()?.focus()?;
        let row = focus
            .ancestor(gtk::ListBoxRow::static_type())
            .and_downcast::<gtk::ListBoxRow>()?;
        let at = usize::try_from(row.index()).ok()?;
        Some((lines.get(at)?.to, at))
    }

    /// The place that Enter would choose.
    fn reached(&self, lines: &[Choice]) -> Option<Destination> {
        Some(lines.get(self.reach.get()?)?.to)
    }

    /// Puts back what a new list took: the focus on the same line (or on the
    /// place where it was, when the line is gone), the selection, the scroll.
    fn settle(
        &self,
        lines: &[Choice],
        focused: Option<(Destination, usize)>,
        selected: Option<Destination>,
        scrolled: f64,
    ) {
        if self.search.is_visible() {
            let at = selected
                .and_then(|to| lines.iter().position(|c| c.to == to))
                .filter(|&at| self.row(at).is_some_and(|row| row.is_visible()));
            if at.is_some() {
                self.reach_line(at);
            }
        }
        if let Some((to, was)) = focused {
            let at = lines
                .iter()
                .position(|choice| choice.to == to)
                .unwrap_or_else(|| was.min(lines.len().saturating_sub(1)));
            if let Some(row) = self.row(at) {
                row.grab_focus();
            }
        }
        // The adjustment limits itself to the new size once it is laid out.
        let adjustment = self.scroller.vadjustment();
        adjustment.set_value(scrolled);
        glib::idle_add_local_once(move || adjustment.set_value(scrolled));
    }
}

/// A line: the name, and the check where the article is. The name is a label
/// that is never markup, cut at the end with the whole of it in a tooltip.
fn row_of(choice: &Choice) -> gtk::ListBoxRow {
    let label = gtk::Label::builder()
        .label(&choice.title)
        .use_markup(false)
        .xalign(0.0)
        .hexpand(true)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .build();
    let held = gtk::Box::builder().spacing(12).build();
    held.append(&label);
    let check = gtk::Image::from_icon_name("object-select-symbolic");
    check.set_visible(choice.here);
    held.append(&check);

    let row = gtk::ListBoxRow::builder()
        .child(&held)
        .css_classes(["folders-choice"])
        .build();
    // The tooltip reads the text as it is, and the name may be long.
    row.set_tooltip_text(Some(&choice.title));
    row.update_property(&[gtk::accessible::Property::Label(&choice.title)]);
    row
}

#[cfg(test)]
mod tests;
