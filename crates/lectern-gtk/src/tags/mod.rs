// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Tags on the screens (TAR-070): the Edit Tags popover (T) with the
//! article's tags, the entry with suggestions and the creation of one that
//! does not exist, and Rename Tag… on the sidebar's tag rows.
//!
//! There is no Delete Tag: Instapaper's API has none, and a tag without
//! articles leaves the list by itself.
//!
//! **Every change counts at once.** Enter, a click on a suggestion and the "x"
//! of a chip are commands of the core; the popover has no Save and no Cancel,
//! shows no toast for a change that is in plain view, and follows the core's
//! events to draw what changed. Ctrl+Z undoes them like any action.

mod chip;
mod editor;
mod rename;
mod suggest;

#[cfg(test)]
mod tests;

use gettextrs::gettext;
use lectern_core::facade::events::Articles;
use lectern_core::facade::input::Name;
use lectern_core::facade::row::{Row, Sidebar};
use lectern_core::facade::{Event, FacadeError};
use lectern_core::library::tags::TagCount;
use lectern_core::library::types::Tag;
use lectern_core::library::LibraryError;
use relm4::gtk::glib;
use relm4::{gtk, ComponentParts, ComponentSender, SimpleComponent};

use gtk::prelude::*;

use crate::actions::catalog::Id;
use crate::contract::{ItemId, Notice, Services, TagId, UndoId};
use crate::core::latest::{Latest, Ticket};
use crate::core::{ask, listen, words};

use editor::Editor;
use suggest::{Entry, Offer};

// The one tag chip of the app, for the list and the reader to use.
pub use chip::chip;

/// The button and its popover.
pub struct EditTags {
    /// The button, which the popover hangs from and the dialog is shown over.
    button: gtk::MenuButton,
    item: Option<ItemId>,
    /// The tag whose row opened the menu of the sidebar.
    target: Option<TagId>,
    /// What the screen asks and listens with.
    services: Services,
    editor: Editor,
    /// The article that the popover is open on, and `None` while it is closed.
    /// Every command is for it and never for `item`: when the list goes to
    /// another article, an Enter may already be in the queue behind it.
    ///
    /// Nothing is read while the popover is closed: the reader records its
    /// progress all the time, and each record is an event.
    editing: Option<ItemId>,
    /// The tags of the article, in the library's order.
    have: Vec<Tag>,
    /// What is in the entry.
    typed: String,
    /// What was in the entry when the list left an article by itself, for when
    /// the popover opens on that article again.
    kept: Option<(ItemId, String)>,
    /// What the core answered, and the text that it answered to.
    found: Vec<TagCount>,
    asked: String,
    offer: Offer,
    /// The suggestion that Up and Down chose, which Enter adds. It is the
    /// suggestion and not its place, which the events of the core change.
    chosen: Option<Entry>,
    reading: Latest,
    suggesting: Latest,
    naming: Latest,
    /// The dialog of Rename Tag…, while it is on screen.
    renaming: Option<Renaming>,
    /// What had the keyboard when the popover opened, to give it back.
    came_from: Option<glib::WeakRef<gtk::Widget>>,
}

/// A dialog of Rename Tag… on screen.
struct Renaming {
    dialog: rename::Dialog,
    tag: TagId,
    /// The rename that it waits for, once it was asked.
    waiting: Option<Ticket>,
}

/// What it takes to start it.
#[derive(Debug)]
pub struct Init {
    pub services: Services,
}

/// What it is told.
pub enum Input {
    /// The item whose tags the popover edits. The screen asks the core for
    /// its tags and for the suggestions (`core.tags(prefix, limit)`).
    Item(Option<ItemId>),
    /// The tag whose row opened the menu of the sidebar (from its
    /// `setup-menu`), `None` when the menu closed: Rename Tag… acts on it.
    ///
    /// The popover of Edit Tags (T) hangs from the Edit Tags button wherever
    /// it is: in the header, or in the bottom bar when the window is narrow.
    Target(Option<TagId>),
    /// An action of this screen's was fired: Edit Tags opens the popover,
    /// Rename Tag… opens the dialog of the tag whose row opened the menu.
    Action(Id),

    // What follows is the screen's own wiring: nobody outside sends it.
    /// What the core says.
    Core(Box<Event>),
    /// The popover opened, and closed.
    Opened,
    Closed,
    /// The article, with its tags, as the core has it.
    Read(Ticket, Box<Result<Row, FacadeError>>),
    /// The person typed, or the entry was emptied.
    Typed(String),
    /// The tags that match the text that was asked.
    Suggested(Ticket, String, Box<Result<Vec<TagCount>, FacadeError>>),
    /// Up (-1) or Down (1) in the entry.
    Choose(i32),
    /// Enter in the entry, with what was in it: the entry is empty already.
    Submit(String),
    /// The suggestion that was clicked, by its name.
    Add(String),
    /// The answer about a tag, with the article and with what was typed, which
    /// comes back to the entry when the tag was not put.
    Added(ItemId, String, Result<Option<UndoId>, FacadeError>),
    /// A tag to take off the article.
    Remove(TagId),
    Removed(Result<Option<UndoId>, FacadeError>),
    /// The sidebar's answer about the tag of the menu, which gives its name.
    Named(Box<Result<Sidebar, FacadeError>>),
    /// Rename was pressed, with the name as typed.
    Rename(String),
    Renamed(Ticket, Result<Option<UndoId>, FacadeError>),
    /// The dialog of Rename Tag… closed.
    RenameClosed,
}

/// The names of tags come from outside and may be what the person keeps
/// private, so a message never shows one: relm4 records the `Debug` of every
/// message in a span, and the app drops those spans, but this does not rely
/// on that.
impl std::fmt::Debug for Input {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Item(item) => write!(f, "Item({item:?})"),
            Self::Target(tag) => write!(f, "Target({tag:?})"),
            Self::Action(id) => write!(f, "Action({id:?})"),
            Self::Core(_) => f.write_str("Core"),
            Self::Opened => f.write_str("Opened"),
            Self::Closed => f.write_str("Closed"),
            Self::Read(_, answer) => write!(f, "Read({})", answer.is_ok()),
            Self::Typed(text) => write!(f, "Typed({} chars)", text.chars().count()),
            Self::Suggested(_, asked, answer) => {
                write!(
                    f,
                    "Suggested({} chars, {})",
                    asked.chars().count(),
                    answer.is_ok()
                )
            }
            Self::Choose(step) => write!(f, "Choose({step})"),
            Self::Submit(text) => write!(f, "Submit({} chars)", text.chars().count()),
            Self::Add(name) => write!(f, "Add({} chars)", name.chars().count()),
            Self::Added(_, _, answer) => write!(f, "Added({})", answer.is_ok()),
            Self::Remove(tag) => write!(f, "Remove({tag:?})"),
            Self::Removed(answer) => write!(f, "Removed({})", answer.is_ok()),
            Self::Named(answer) => write!(f, "Named({})", answer.is_ok()),
            Self::Rename(name) => write!(f, "Rename({} chars)", name.chars().count()),
            Self::Renamed(_, answer) => write!(f, "Renamed({})", answer.is_ok()),
            Self::RenameClosed => f.write_str("RenameClosed"),
        }
    }
}

#[cfg(test)]
impl EditTags {
    /// The article whose tags the popover would edit, for the tests of the
    /// actions.
    pub(crate) fn item(&self) -> Option<ItemId> {
        self.item
    }
}

#[relm4::component(pub)]
impl SimpleComponent for EditTags {
    type Init = Init;
    type Input = Input;
    type Output = ();

    view! {
        gtk::MenuButton {
            set_icon_name: "tag-symbolic",
            #[watch]
            set_sensitive: model.item.is_some(),
        }
    }

    fn init(
        init: Self::Init,
        root: Self::Root,
        sender: ComponentSender<Self>,
    ) -> ComponentParts<Self> {
        listen(&init.services.core, &sender, |event| {
            Input::Core(Box::new(event))
        });
        let model = Self {
            button: root.clone(),
            item: None,
            target: None,
            services: init.services,
            editor: Editor::new(&sender),
            editing: None,
            have: Vec::new(),
            typed: String::new(),
            kept: None,
            found: Vec::new(),
            asked: String::new(),
            offer: Offer::default(),
            chosen: None,
            reading: Latest::default(),
            suggesting: Latest::default(),
            naming: Latest::default(),
            renaming: None,
            came_from: None,
        };
        Id::EditTags.set_tooltip(&root, false);
        root.set_popover(Some(&model.editor.popover));
        let widgets = view_output!();
        ComponentParts { model, widgets }
    }

    fn update(&mut self, message: Self::Input, sender: ComponentSender<Self>) {
        match message {
            Input::Item(item) => self.set_item(item),
            Input::Target(target) => self.target = target,
            Input::Action(Id::EditTags) => {
                if self.item.is_some() {
                    if !self.button.is_active() {
                        let focus = self.button.root().and_then(|root| root.focus());
                        self.came_from = focus.map(|focus| focus.downgrade());
                    }
                    self.button.popup();
                }
            }
            Input::Action(Id::RenameTag) => self.ask_name(&sender),
            Input::Action(_) => {}
            Input::Core(event) => self.on_event(&event, &sender),
            Input::Opened => {
                self.editing = self.item;
                self.give_back_text();
                self.read(&sender);
                self.suggest(&sender);
            }
            Input::Closed => self.closed(),
            Input::Read(ticket, answer) => self.on_read(ticket, *answer),
            Input::Typed(text) => {
                self.typed = text;
                self.choose_none();
                if self.editing.is_some() {
                    self.suggest(&sender);
                }
            }
            Input::Suggested(ticket, asked, answer) => self.on_suggested(ticket, asked, *answer),
            Input::Choose(step) => self.choose(step),
            Input::Submit(text) => {
                let chosen = self.chosen.as_ref().map(|entry| entry.name().to_owned());
                let name = chosen.unwrap_or_else(|| text.clone());
                // What was chosen is for this Enter, and not for the next.
                self.choose_none();
                self.add(&name, text, &sender);
            }
            Input::Add(name) => {
                let typed = self.editor.entry.text().to_string();
                self.editor.entry.set_text("");
                self.add(&name, typed, &sender);
            }
            Input::Added(item, typed, answer) => {
                // The chip comes with the core's event.
                if let Err(error) = answer {
                    self.services.toasts.error(&error);
                    let entry = &self.editor.entry;
                    if self.editing == Some(item) && entry.text().is_empty() {
                        entry.set_text(&typed);
                        entry.set_position(-1);
                    }
                }
            }
            Input::Remove(tag) => {
                if let Some(item) = self.editing {
                    // The chip that has the keyboard goes with the event.
                    self.editor.entry.grab_focus_without_selecting();
                    let task = self.services.core.remove_tag(item, tag);
                    ask(&sender, async move { Input::Removed(task.await) });
                }
            }
            Input::Removed(answer) => {
                if let Err(error) = answer {
                    self.services.toasts.error(&error);
                }
            }
            Input::Named(answer) => self.on_named(*answer, &sender),
            Input::Rename(typed) => self.rename(&typed, &sender),
            Input::Renamed(ticket, answer) => self.on_renamed(ticket, answer),
            Input::RenameClosed => self.renaming = None,
        }
    }
}

// --- Edit Tags ---------------------------------------------------------------

impl EditTags {
    fn set_item(&mut self, item: Option<ItemId>) {
        if item == self.item {
            return;
        }
        self.item = item;
        self.reading.cancel();
        self.have.clear();
        self.editor.show_unread();
        // The popover is about the article that it opened on, and goes with it.
        // The person did not close it: what they typed waits for that article.
        if let Some(left) = self.editing {
            let text = self.editor.entry.text();
            if !text.trim().is_empty() {
                self.kept = Some((left, text.to_string()));
            }
            self.editor.popover.popdown();
        }
    }

    fn closed(&mut self) {
        self.editing = None;
        self.reading.cancel();
        self.suggesting.cancel();
        // What was typed is not kept for the next time it opens.
        self.editor.entry.set_text("");
        self.choose_none();
        self.give_back_keyboard();
    }

    /// The entry gets the keyboard, and what was typed for this article when
    /// the list left it.
    fn give_back_text(&mut self) {
        let entry = &self.editor.entry;
        entry.grab_focus_without_selecting();
        if let Some((_, text)) = self.kept.take_if(|(item, _)| self.editing == Some(*item)) {
            entry.set_text(&text);
            entry.set_position(-1);
        }
    }

    /// GTK leaves the keyboard on the button when the popover closes. With T
    /// it was elsewhere, as on a row of the list or in the article, and it goes
    /// back there, unless the person put it somewhere else since.
    fn give_back_keyboard(&mut self) {
        let Some(widget) = self.came_from.take().and_then(|from| from.upgrade()) else {
            return;
        };
        let on_the_button = self
            .button
            .root()
            .and_then(|root| root.focus())
            .is_none_or(|focus| focus.is_ancestor(&self.button) || focus == self.button);
        if on_the_button && widget.is_mapped() {
            widget.grab_focus();
        }
    }

    fn on_event(&mut self, event: &Event, sender: &ComponentSender<Self>) {
        let Some(item) = self.item else {
            return;
        };
        match event {
            // The article is gone, here or on another device: nothing is left
            // to edit.
            Event::Articles(Articles::Removed { items }) if items.contains(&item) => {
                self.set_item(None);
            }
            Event::Reload | Event::Tags | Event::Articles(Articles::Unknown)
                if self.editing.is_some() =>
            {
                self.read(sender);
                self.suggest(sender);
            }
            Event::Articles(Articles::Changed { items })
                if self.editing == Some(item) && items.contains(&item) =>
            {
                self.read(sender);
                self.suggest(sender);
            }
            _ => {}
        }
    }

    /// Asks for the article, which has its tags.
    fn read(&self, sender: &ComponentSender<Self>) {
        let Some(item) = self.editing else {
            return;
        };
        let ticket = self.reading.ask();
        let task = self.services.core.item(item);
        ask(
            sender,
            async move { Input::Read(ticket, Box::new(task.await)) },
        );
    }

    fn on_read(&mut self, ticket: Ticket, answer: Result<Row, FacadeError>) {
        if !self.reading.is_current(ticket) {
            return;
        }
        match answer {
            Ok(row) => {
                self.have = row.tags;
                self.editor.show_have(&self.have);
                self.draw_offer();
            }
            Err(FacadeError::Library(LibraryError::NotFound)) => {
                // It is gone, and the popover with it; the window and the
                // list say so in their own way.
                self.set_item(None);
            }
            Err(error) => self.services.toasts.error(&error),
        }
    }

    /// Asks for the tags that match what is typed.
    fn suggest(&self, sender: &ComponentSender<Self>) {
        let ticket = self.suggesting.ask();
        let typed = self.typed.trim().to_owned();
        let task = self.services.core.tags(typed.clone(), suggest::ASKED);
        ask(sender, async move {
            Input::Suggested(ticket, typed, Box::new(task.await))
        });
    }

    fn on_suggested(
        &mut self,
        ticket: Ticket,
        asked: String,
        answer: Result<Vec<TagCount>, FacadeError>,
    ) {
        if !self.suggesting.is_current(ticket) {
            return;
        }
        match answer {
            Ok(found) => {
                self.found = found;
                self.asked = asked;
                self.draw_offer();
            }
            Err(error) => self.services.toasts.error(&error),
        }
    }

    /// Up and Down walk the suggestions; past either end is the text as typed.
    fn choose(&mut self, step: i32) {
        let entries = &self.offer.entries;
        let at = self.chosen_at();
        let next = match (at, step > 0) {
            (None, true) => Some(0),
            (None, false) => entries.len().checked_sub(1),
            (Some(at), true) => Some(at + 1),
            (Some(at), false) => at.checked_sub(1),
        };
        self.chosen = next.and_then(|at| entries.get(at)).cloned();
        self.redraw_offer();
    }

    /// Nothing is chosen, and nothing looks chosen, at once: the next answer of
    /// the core may take long, and an Enter would not add what is marked.
    fn choose_none(&mut self) {
        if self.chosen.take().is_some() {
            self.redraw_offer();
        }
    }

    /// Where the chosen suggestion is now.
    fn chosen_at(&self) -> Option<usize> {
        let chosen = self.chosen.as_ref()?;
        self.offer.entries.iter().position(|entry| entry == chosen)
    }

    /// Puts the tag called `name` on the article, making it if it is new.
    /// `typed` is what was in the entry, which is empty by now and has the
    /// keyboard, for the next tag.
    fn add(&self, name: &str, typed: String, sender: &ComponentSender<Self>) {
        let (Some(item), Some(name)) = (self.editing, Name::new(name)) else {
            return;
        };
        self.editor.entry.grab_focus_without_selecting();
        let task = self.services.core.add_tag(item, name);
        ask(sender, async move { Input::Added(item, typed, task.await) });
    }

    /// Works out the suggestions again, from what the core answered, and draws
    /// them.
    fn draw_offer(&mut self) {
        self.offer = suggest::offer(&self.asked, &self.found, &self.have);
        if self.chosen_at().is_none() {
            self.chosen = None;
        }
        self.redraw_offer();
    }

    fn redraw_offer(&mut self) {
        let chosen = self.chosen_at();
        self.editor
            .show_offer(&self.offer, chosen, self.typed.trim().is_empty());
    }
}

// --- Rename Tag… -------------------------------------------------------------

impl EditTags {
    /// Rename Tag… was chosen on a row: the menu gave the tag, and its name is
    /// what the sidebar counts under it.
    fn ask_name(&self, sender: &ComponentSender<Self>) {
        let Some(tag) = self.target else {
            return;
        };
        if self.renaming.is_some() {
            return;
        }
        let task = self.services.core.sidebar(0, Some(tag));
        ask(sender, async move { Input::Named(Box::new(task.await)) });
    }

    fn on_named(&mut self, answer: Result<Sidebar, FacadeError>, sender: &ComponentSender<Self>) {
        match answer {
            // A tag that is gone has nothing to rename: the sidebar drops its
            // row by itself.
            Ok(sidebar) => {
                let Some(TagCount { tag, .. }) = sidebar.open_tag else {
                    return;
                };
                if self.renaming.is_some() {
                    return;
                }
                let dialog = rename::Dialog::new(&tag.name, sender);
                dialog.present(&self.button);
                self.renaming = Some(Renaming {
                    dialog,
                    tag: tag.id,
                    waiting: None,
                });
            }
            Err(error) => self.services.toasts.error(&error),
        }
    }

    /// Rename was pressed: the dialog turns, and the answer comes back to it
    /// if it is still there.
    fn rename(&mut self, typed: &str, sender: &ComponentSender<Self>) {
        let (Some(name), Some(open)) = (Name::new(typed), self.renaming.as_mut()) else {
            return;
        };
        let ticket = self.naming.ask();
        open.waiting = Some(ticket);
        open.dialog.working();
        let task = self.services.core.rename_tag(open.tag, name);
        ask(sender, async move { Input::Renamed(ticket, task.await) });
    }

    fn on_renamed(&mut self, ticket: Ticket, answer: Result<Option<UndoId>, FacadeError>) {
        let waiting = self
            .renaming
            .as_mut()
            .filter(|open| open.waiting == Some(ticket));
        match (waiting, answer) {
            // The sidebar shows the new name; the undo is Ctrl+Z.
            (Some(open), Ok(_)) => open.dialog.close(),
            // The dialog is open: it says what happened, with the text kept.
            (Some(open), Err(error)) => {
                open.waiting = None;
                open.dialog.refused(&refusal(&error));
            }
            // The dialog was closed meanwhile, and the work went on.
            (None, Ok(_)) => {}
            (None, Err(error)) => self.services.toasts.show(Notice::plain(refusal(&error))),
        }
    }
}

/// What is said of a refused rename, in the dialog or in a toast. What is
/// taken, or gone, is known to be a tag here, which the core's own sentences
/// cannot say.
fn refusal(error: &FacadeError) -> String {
    match error {
        FacadeError::Library(LibraryError::Duplicate) => {
            gettext("A tag with that name already exists.")
        }
        FacadeError::Library(LibraryError::NotFound) => {
            gettext("That tag is no longer in your library.")
        }
        other => words::sentence(other),
    }
}
