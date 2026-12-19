// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The example screen: small, complete, and **the only model** for the twelve
//! screens (TAR-065 to TAR-076). Copy its shape, not its looks.
//!
//! It shows, in this order, what every screen that lists or changes articles
//! does:
//!
//! 1. **Subscribe.** The `Init` carries [`Services`]; `init` calls
//!    `listen(&core, &sender, Input::Core)`. The first event of a subscription
//!    is `Event::Reload`: the first load goes through the same code as every
//!    later reload, and no screen loads "at start" apart from it.
//! 2. **Load.** `Listing::on_event` says what to ask; `run` asks the core, and
//!    the answer comes back as an `Input` with the ticket it was asked with.
//! 3. **Page 2.** `Input::More` asks `Listing::more`; the next page is added,
//!    and a reload that comes meanwhile takes the old page with it.
//! 4. **A command.** `Input::Archive` calls `core.move_to`. The row does not
//!    leave here: it leaves when the core's event says so (step 5).
//! 5. **Its event.** `Event::Articles(Changed)` makes `Listing` ask for the
//!    rows; the answer is applied minus what changed or left meanwhile.
//! 6. **Its toast, with Undo.** The command's answer is an `UndoId`:
//!    `Notice::with_undo` puts it in the toast through `services.toasts`. The
//!    window asks the core `can_undo` before it shows the button and again at
//!    each reload, and it owns what undoing does.
//! 7. **Its errors.** A failed command is a toast with the sentence of
//!    `core::words`; a failed reload is a line under the list and a toast.
//!
//! Rules that hold for every screen, seen here:
//!
//! - The screen never blocks: it asks, and `core::ask` awaits on GTK's own loop.
//! - The rules of what the list holds are in `core::listing`, tested there
//!   with no display; this file is the glue and has its own tests of the glue.
//! - A string the person reads is `gettext`, and a sentence of an error comes
//!   from `core::words`, never from the screen.
//! - The window is never asked for anything: the toast goes through
//!   `services.toasts`, a dialog through an `Output` that the window presents.
//!
//! The module is compiled in the tests only: it is a model, not a screen.

use gettextrs::gettext;
use lectern_core::facade::input::Destination;
use lectern_core::facade::row::{Page, Row};
use lectern_core::facade::{Event, FacadeError};
use relm4::{gtk, ComponentParts, ComponentSender, SimpleComponent};

use gtk::prelude::*;

use crate::contract::{ItemId, Notice, Services, UndoId, View};
use crate::core::latest::Ticket;
use crate::core::listing::{Ask, Listing, Outcome};
use crate::core::rows::{Change, Question};
use crate::core::{ask, listen, words};

/// How many rows one page has.
pub const PAGE: u32 = 50;

/// The screen.
pub struct Example {
    services: Services,
    listing: Listing,
    /// The widget that shows the rows: the model holds it because `Change`s
    /// are applied to it, one by one, in order.
    rows: gtk::ListBox,
    /// The sentence of the last failed reload, until a reload works.
    failure: Option<String>,
}

/// What it takes to start it.
#[derive(Debug)]
pub struct Init {
    pub services: Services,
    pub view: View,
}

/// What it is told.
#[derive(Debug)]
pub enum Input {
    /// What the core says (the screen's own wiring).
    Core(Event),
    /// The answers of the core, with the ticket they were asked with (the
    /// screen's own wiring).
    Reloaded(Ticket, Result<Page, FacadeError>),
    Paged(Ticket, Result<Page, FacadeError>),
    Rows(Question, Result<Vec<Row>, FacadeError>),
    /// The person reached the end of the rows.
    More,
    /// The person chose a row, or none.
    Select(Option<ItemId>),
    /// The person asked to archive the row that is chosen.
    Archive,
    /// The core's answer to the command: whether it can be undone.
    Archived(Result<Option<UndoId>, FacadeError>),
}

#[relm4::component(pub)]
impl SimpleComponent for Example {
    type Init = Init;
    type Input = Input;
    type Output = ();

    view! {
        gtk::Box {
            set_orientation: gtk::Orientation::Vertical,

            gtk::ScrolledWindow {
                set_vexpand: true,
                set_child: Some(&model.rows),
            },
            gtk::Label {
                #[watch]
                set_label: model.failure.as_deref().unwrap_or_default(),
                #[watch]
                set_visible: model.failure.is_some(),
            },
        }
    }

    fn init(
        init: Self::Init,
        root: Self::Root,
        sender: ComponentSender<Self>,
    ) -> ComponentParts<Self> {
        // 1. Subscribe: the first event is `Reload`, which loads.
        listen(&init.services.core, &sender, Input::Core);

        let rows = gtk::ListBox::new();
        rows.connect_row_selected({
            let sender = sender.clone();
            move |_, row| {
                let item = row.and_then(|row| item_of(row.widget_name().as_str()));
                // The list widget is destroyed after the screen: a selection
                // that clears then has nobody to tell.
                let _ = sender.input_sender().send(Input::Select(item));
            }
        });
        let model = Self {
            services: init.services,
            listing: Listing::new(init.view, PAGE),
            rows,
            failure: None,
        };
        let widgets = view_output!();
        ComponentParts { model, widgets }
    }

    fn update(&mut self, message: Self::Input, sender: ComponentSender<Self>) {
        let outcome = match message {
            // 2. Load, and 5. its event.
            Input::Core(event) => self.listing.on_event(&event),
            Input::Reloaded(ticket, answer) => {
                let outcome = self.listing.reloaded(ticket, answer);
                if outcome.error.is_none() && !self.listing.is_loading() {
                    self.failure = None;
                }
                outcome
            }
            // 3. Page 2.
            Input::More => Outcome {
                asks: self.listing.more().into_iter().collect(),
                ..Outcome::default()
            },
            Input::Paged(ticket, answer) => self.listing.paged(ticket, answer),
            Input::Rows(question, answer) => self.listing.rows_answered(&question, answer),
            Input::Select(item) => {
                self.listing.select(item);
                Outcome::default()
            }
            // 4. A command.
            Input::Archive => {
                if let Some(item) = self.listing.held().selected() {
                    let task = self.services.core.move_to(item, Destination::Archive);
                    ask(&sender, async move { Input::Archived(task.await) });
                }
                Outcome::default()
            }
            // 6. Its toast, with Undo; 7. its error.
            Input::Archived(answer) => {
                match answer {
                    Ok(Some(undo)) => self
                        .services
                        .toasts
                        .show(Notice::with_undo(gettext("Article archived"), undo)),
                    // Nothing changed, so there is nothing to undo.
                    Ok(None) => {}
                    Err(error) => self.services.toasts.error(&error),
                }
                Outcome::default()
            }
        };
        self.apply(outcome, &sender);
    }
}

impl Example {
    /// Applies what `Listing` said, in this order: the changes to the widget,
    /// the questions to the core, the error to the person.
    fn apply(&mut self, outcome: Outcome, sender: &ComponentSender<Self>) {
        for change in outcome.changes {
            self.apply_change(change);
        }
        for question in outcome.asks {
            self.run(question, sender);
        }
        if let Some(error) = outcome.error {
            // Shown, not swallowed: a line under the list and a toast.
            self.failure = Some(words::sentence(&error));
            self.services.toasts.error(&error);
        }
    }

    /// Asks the core. The work starts on the core's runtime now; the future
    /// only waits, on GTK's loop, and its answer goes to nobody if the screen
    /// is gone by then. A question that must stop with the screen, or when the
    /// person gives it up, is asked with `core::ask_while_wanted`.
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

    fn apply_change(&self, change: Change) {
        match change {
            Change::Insert { at, row } => {
                let at = i32::try_from(at).unwrap_or(i32::MAX);
                self.rows.insert(&row_widget(&row), at);
            }
            Change::Update { at, row } => {
                let at = i32::try_from(at).unwrap_or(i32::MAX);
                // The row stays where it is, so the selection and the scroll
                // stay: only what it shows changes.
                if let Some(existing) = self.rows.row_at_index(at) {
                    existing.set_child(Some(&gtk::Label::new(Some(&title_of(&row)))));
                }
            }
            Change::Remove { at, .. } => {
                let at = i32::try_from(at).unwrap_or(i32::MAX);
                if let Some(existing) = self.rows.row_at_index(at) {
                    self.rows.remove(&existing);
                }
            }
        }
    }
}

fn title_of(row: &Row) -> String {
    row.item
        .title
        .clone()
        .unwrap_or_else(|| gettext("Untitled"))
}

/// The widget of a row: its name holds the article's id, so that a selection
/// finds the article.
fn row_widget(row: &Row) -> gtk::ListBoxRow {
    let widget = gtk::ListBoxRow::new();
    widget.set_widget_name(&row.item.id.0.to_string());
    widget.set_child(Some(&gtk::Label::new(Some(&title_of(row)))));
    widget
}

/// The article of a row widget, from its name.
fn item_of(name: &str) -> Option<ItemId> {
    name.parse().ok().map(ItemId)
}

#[cfg(test)]
mod tests;
