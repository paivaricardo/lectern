// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Folders on the screens (TAR-071): New Folder…, Rename Folder… (only for a
//! folder that is only in Lectern), Move Up, Move Down, Delete Folder with
//! Undo, the drop of an article on a folder, and the Move to Folder… popover,
//! which lists Inbox and the folders that can take the article and says why
//! the others cannot (`shell.md`, "Folders").
//!
//! The rows and the menu of the sidebar are drawn by `sections`; this screen
//! is what each item of that menu does, and the dialogs and the popover.
//!
//! - **The folder of a menu** is `Input::Target`, told when the menu of a row
//!   opens. Rename, Move and Delete act on it.
//! - **Where a folder is born** is the core's to decide (an account, the
//!   switch of the sync): the dialog does not ask.
//! - **Undo.** Delete Folder acts at once and its toast has Undo. Renaming and
//!   moving a folder up or down say nothing: the sidebar shows it, and Ctrl+Z
//!   undoes it all the same.
//! - **Names come from outside**: they are never markup and never in a log, so
//!   no `Input` carries one that `Debug` would print ([`Private`]).

mod accepting;
mod choices;
mod dialog;
mod naming;
mod order;
mod popover;
mod words;

#[cfg(test)]
mod neighbours;
#[cfg(test)]
mod tests;

use std::fmt;

use lectern_core::facade::{Event, FacadeError};
use lectern_core::library::types::Folder;
use lectern_core::library::LibraryError;
use relm4::adw::prelude::*;
use relm4::{adw, gtk, ComponentParts, ComponentSender, SimpleComponent};

use crate::actions::catalog::{self, Id};
use crate::contract::{Destination, FolderId, ItemId, Notice, Services, UndoId};
use crate::core::latest::{Latest, Ticket};
use crate::core::{ask, ask_while_wanted, listen, words as sentences, Wanted};

pub use accepting::{accepting, Accepting};
pub use popover::{MoveInit, MoveInput, MoveToFolder};

use dialog::{NameDialog, GO};
use naming::Typed;
use order::Step;
use words::Place;

/// A value that `Debug` does not show: the names of folders ride on messages
/// that relm4 may print, and a name is never in a log.
pub struct Private<T>(pub T);

impl<T> fmt::Debug for Private<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Private(..)")
    }
}

/// What the dialog is for, while it is open.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Open {
    New,
    /// The folder, and the name it has now (the core may change it under the
    /// dialog: a phone that renamed it).
    Rename {
        folder: FolderId,
        name: String,
    },
}

/// What an action does with a fresh reading of the folders.
#[derive(Debug, Clone, Copy)]
pub enum Next {
    Rename(FolderId),
    Delete(FolderId),
    Move(FolderId, Step),
    Drop(ItemId, Destination),
}

/// The dialogs and the commands of the folders.
///
/// Its root is the dialog of New Folder… and Rename Folder…; the window
/// presents it when `Output::Present` says so.
pub struct Folders {
    services: Services,
    /// The folder whose menu opened last.
    target: Option<FolderId>,
    /// The folders in order, as the core said last: it tells which of Move Up
    /// and Move Down the menu may offer.
    known: Vec<Folder>,
    reads: Latest,
    dialog: NameDialog,
    open: Option<Open>,
    /// The request of the dialog, while the core is asked: dropped, it is
    /// given up.
    asking: Option<Wanted>,
    asks: Latest,
    /// The question of who takes the article that is being dragged: a drag that
    /// began or ended makes the questions before it old.
    drags: Latest,
    /// The dialog says that the name is taken, from what the screen knows.
    shows_taken: bool,
    /// What asked the dialog to close was Create or Rename: it is not a Cancel,
    /// even when the name turned out to be one that cannot be asked for.
    went: bool,
}

/// What it takes to start it.
#[derive(Debug)]
pub struct Init {
    pub services: Services,
}

/// What it is told.
#[derive(Debug)]
pub enum Input {
    /// An action of this screen's was fired: New Folder… and Rename Folder…
    /// open the dialog; Rename, Move Up, Move Down and Delete Folder act on
    /// `target`, the folder whose row opened the menu.
    Action(Id),
    /// The folder that the sidebar's menu opened on, from the `setup-menu`
    /// of its row (`sections` builds that menu from the catalog: Rename
    /// Folder…, Move Up, Move Down, Delete Folder); `None` when the menu
    /// closed.
    Target(Option<FolderId>),
    /// An article was dropped on a row of the sidebar (`contract::drag`):
    /// Inbox, the Archive or a folder.
    Drop { item: ItemId, to: Destination },
    /// An article is being dragged (`Some`), or the drag ended or was
    /// cancelled (`None`). The answer is `Output::Accepting`: who takes it.
    Dragging(Option<ItemId>),

    // What follows is this screen's own wiring: nobody outside sends it.
    /// What the core says.
    Core(Event),
    /// The folders, read because they changed.
    Listed(Ticket, Result<Private<Vec<Folder>>, FacadeError>),
    /// The folders, read for an action that needs them as they are now.
    Read(Next, Result<Private<Vec<Folder>>, FacadeError>),
    /// The field of the dialog changed.
    Typed,
    /// Create or Rename was pressed, or Enter in the field.
    Go,
    /// Cancel, or Esc once it is told apart from a button.
    Cancelled,
    /// The dialog was asked to close, which it does not do by itself: by Esc,
    /// or by a button, whose response comes right after.
    CloseAsked,
    /// What was queued with it has been handled.
    CloseSettled,
    /// The dialog closed, however it did.
    Closed,
    /// Who takes the article that is being dragged, for the question with this
    /// ticket.
    Accepted(Ticket, Result<Accepting, FacadeError>),
    /// The core's answer to what the dialog asked.
    Made(Ticket, Result<(), FacadeError>),
    /// Delete Folder's answer, with the name of the folder for the toast.
    Deleted(Private<String>, Result<UndoId, FacadeError>),
    /// Move Up and Move Down's answer.
    Reordered(Result<UndoId, FacadeError>),
    /// A drop's answer, with the name of the folder if it was one.
    Dropped(
        Private<Option<String>>,
        Destination,
        Result<Option<UndoId>, FacadeError>,
    ),
}

/// What it says.
#[derive(Debug)]
pub enum Output {
    /// The dialog has what it needs to show: the window presents it. The
    /// dialogs of the app are presented by the window, from what the screen
    /// hands over, so that no screen reaches for the window.
    Present,
    /// Who takes the article that is being dragged: `Some` once the core has
    /// said, `None` when the drag ended. Until `Some` comes nothing is dimmed,
    /// and an answer that comes after the drag ended is not sent.
    Accepting(Option<Accepting>),
}

#[cfg(test)]
impl Folders {
    /// The folder that the actions are about, for the tests of the window.
    pub(crate) fn target(&self) -> Option<FolderId> {
        self.target
    }
}

#[relm4::component(pub)]
impl SimpleComponent for Folders {
    type Init = Init;
    type Input = Input;
    type Output = Output;

    view! {
        adw::AlertDialog {}
    }

    fn init(
        init: Self::Init,
        root: Self::Root,
        sender: ComponentSender<Self>,
    ) -> ComponentParts<Self> {
        listen(&init.services.core, &sender, Input::Core);

        let dialog = NameDialog::new(&root);
        // A signal can come after the screen is gone (the window closes).
        root.connect_response(None, {
            let input = sender.input_sender().clone();
            move |_, response| {
                let _ = input.send(if response == GO {
                    Input::Go
                } else {
                    Input::Cancelled
                });
            }
        });
        root.connect_close_attempt({
            let input = sender.input_sender().clone();
            move |_| {
                let _ = input.send(Input::CloseAsked);
            }
        });
        root.connect_closed({
            let input = sender.input_sender().clone();
            move |_| {
                let _ = input.send(Input::Closed);
            }
        });
        dialog.entry().connect_changed({
            let input = sender.input_sender().clone();
            move |_| {
                let _ = input.send(Input::Typed);
            }
        });

        let model = Self {
            services: init.services,
            target: None,
            known: Vec::new(),
            reads: Latest::default(),
            dialog,
            open: None,
            asking: None,
            asks: Latest::default(),
            drags: Latest::default(),
            shows_taken: false,
            went: false,
        };
        let widgets = view_output!();
        ComponentParts { model, widgets }
    }

    fn update(&mut self, message: Self::Input, sender: ComponentSender<Self>) {
        match message {
            Input::Target(target) => {
                self.target = target;
                self.show_room();
            }
            Input::Action(Id::NewFolder) => self.open_dialog(Open::New, &sender),
            Input::Action(Id::RenameFolder) => {
                if let Some(folder) = self.target {
                    self.read(Next::Rename(folder), &sender);
                }
            }
            Input::Action(Id::DeleteFolder) => {
                if let Some(folder) = self.target {
                    self.read(Next::Delete(folder), &sender);
                }
            }
            Input::Action(Id::MoveUp) => self.step(Step::Up, &sender),
            Input::Action(Id::MoveDown) => self.step(Step::Down, &sender),
            Input::Dragging(item) => self.drag(item, &sender),
            Input::Accepted(ticket, answer) => {
                // Late, or for a drag that is over: nothing is dimmed. A
                // failed question dims nothing either: the core refuses the
                // drop, and says why.
                if let (true, Ok(accepting)) = (self.drags.is_current(ticket), answer) {
                    let _ = sender.output(Output::Accepting(Some(accepting)));
                }
            }
            Input::Drop { item, to } => match to {
                // The toast names the folder, as it is called now.
                Destination::Folder(_) => self.read(Next::Drop(item, to), &sender),
                Destination::Inbox | Destination::Archive => {
                    self.move_item(item, to, None, &sender);
                }
            },

            Input::Core(Event::Reload | Event::Folders) => {
                let ticket = self.reads.ask();
                let answer = self.services.core.folders();
                ask(&sender, async move {
                    Input::Listed(ticket, answer.await.map(Private))
                });
            }
            // Another action is not for this screen, and another event is not
            // about the folders.
            Input::Action(_) | Input::Core(_) => {}
            Input::Listed(ticket, answer) => {
                if self.reads.is_current(ticket) {
                    // A failed reading keeps what was known: the next event
                    // reads again.
                    if let Ok(Private(folders)) = answer {
                        self.known = folders;
                        self.show_room();
                        self.follow_the_folder();
                        // A name that was free may not be any more, or the
                        // other way round.
                        if self.open.is_some() {
                            self.check();
                        }
                    }
                }
            }
            Input::Read(next, answer) => match answer {
                Ok(Private(folders)) => self.act(next, &folders, &sender),
                Err(error) => self.services.toasts.error(&error),
            },

            Input::Typed => {
                self.dialog.show_problem(None);
                self.check();
            }
            Input::Go => self.submit(&sender),
            Input::Cancelled => self.close_dialog(),
            // A button asks the dialog to close and then says its response:
            // this waits for what was queued with it. Create and Rename have
            // asked the core by then, and the dialog stays until it answers; or
            // the name changed under a button that was still sensitive (Enter
            // right after a letter), and it stays with the text.
            Input::CloseAsked => {
                self.went = false;
                sender.input(Input::CloseSettled);
            }
            Input::CloseSettled => {
                if self.asking.is_none() && !self.went {
                    self.close_dialog();
                }
            }
            // It closes only when this screen says so, or with its window.
            Input::Closed => self.forget_dialog(),
            Input::Made(ticket, answer) => {
                if !self.asks.is_current(ticket) {
                    return;
                }
                self.asking = None;
                match answer {
                    Ok(()) => self.close_dialog(),
                    Err(error) => self.show_refusal(&error),
                }
            }
            Input::Deleted(Private(name), answer) => match answer {
                Ok(undo) => self
                    .services
                    .toasts
                    .show(Notice::with_undo(words::deleted(&name), undo)),
                Err(error) => self.services.toasts.error(&error),
            },
            Input::Reordered(answer) => {
                // No toast and no Undo button: the other item is the way back.
                if let Err(error) = answer {
                    self.services.toasts.error(&error);
                }
            }
            Input::Dropped(Private(name), to, answer) => {
                tell_move(&self.services.toasts, to, name.as_deref(), answer);
            }
        }
    }
}

/// What the dialog says of an answer that the core refused: a name that is
/// taken says that it is a folder (the sentence of `core::words` is for
/// anything in the library).
fn problem_of(error: &FacadeError) -> String {
    match error {
        FacadeError::Library(LibraryError::Duplicate) => words::exists(),
        other => sentences::sentence(other),
    }
}

/// What the person is told of a move that the core answered: the toast with
/// Undo, nothing when the article was already there (nothing changed, so
/// there is nothing to undo), or the sentence of a refusal (a folder that
/// cannot take it: the sidebar refuses before, and the core refuses after).
fn tell_move(
    toasts: &crate::contract::Toasts,
    to: Destination,
    folder: Option<&str>,
    answer: Result<Option<UndoId>, FacadeError>,
) {
    match answer {
        Ok(Some(undo)) => {
            let place = match to {
                Destination::Inbox => Place::Inbox,
                Destination::Archive => Place::Archive,
                Destination::Folder(_) => Place::Folder(folder.unwrap_or_default()),
            };
            toasts.show(Notice::with_undo(words::moved(place), undo));
        }
        Ok(None) => {}
        Err(error) => toasts.error(&error),
    }
}

impl Folders {
    /// Reads the folders as they are now, for an action that needs them.
    fn read(&self, next: Next, sender: &ComponentSender<Self>) {
        let answer = self.services.core.folders();
        ask(sender, async move {
            Input::Read(next, answer.await.map(Private))
        });
    }

    /// What an action does, with the folders as the core has them.
    fn act(&mut self, next: Next, folders: &[Folder], sender: &ComponentSender<Self>) {
        let find = |folder: FolderId| folders.iter().find(|candidate| candidate.id == folder);
        match next {
            Next::Rename(folder) => {
                // A folder that is gone has nothing to rename.
                if let Some(found) = find(folder) {
                    let name = found.title.clone();
                    self.open_dialog(Open::Rename { folder, name }, sender);
                }
            }
            Next::Delete(folder) => {
                if let Some(found) = find(folder) {
                    let name = Private(found.title.clone());
                    let task = self.services.core.delete_folder(folder);
                    ask(sender, async move { Input::Deleted(name, task.await) });
                }
            }
            Next::Move(folder, step) => {
                let order: Vec<FolderId> = folders.iter().map(|folder| folder.id).collect();
                if let Some(order) = order::moved(&order, folder, step) {
                    let task = self.services.core.reorder_folders(order);
                    ask(sender, async move { Input::Reordered(task.await) });
                }
            }
            Next::Drop(item, to) => {
                if let Destination::Folder(folder) = to {
                    if let Some(found) = find(folder) {
                        self.move_item(item, to, Some(found.title.clone()), sender);
                    }
                }
            }
        }
    }

    /// A drag of an article began (`Some`) or ended: who takes it is asked of
    /// the core, and the end is said at once.
    fn drag(&self, item: Option<ItemId>, sender: &ComponentSender<Self>) {
        // Every question asked before is old from now on.
        let ticket = self.drags.ask();
        match item {
            Some(item) => {
                let core = self.services.core.clone();
                ask(sender, async move {
                    Input::Accepted(ticket, accepting(core, item).await)
                });
            }
            None => {
                let _ = sender.output(Output::Accepting(None));
            }
        }
    }

    fn step(&self, step: Step, sender: &ComponentSender<Self>) {
        if let Some(folder) = self.target {
            self.read(Next::Move(folder, step), sender);
        }
    }

    fn move_item(
        &self,
        item: ItemId,
        to: Destination,
        name: Option<String>,
        sender: &ComponentSender<Self>,
    ) {
        let task = self.services.core.move_to(item, to);
        ask(sender, async move {
            Input::Dropped(Private(name), to, task.await)
        });
    }

    /// Move Up and Move Down are insensitive for the folder at the end that
    /// way. They are actions of the window, so they are found there.
    fn show_room(&self) {
        let ids: Vec<FolderId> = self.known.iter().map(|folder| folder.id).collect();
        let room = self.target.map_or(
            order::Room {
                up: true,
                down: true,
            },
            |folder| order::room(&ids, folder),
        );
        for window in gtk::Window::list_toplevels() {
            if let Some(map) = window.dynamic_cast_ref::<relm4::gtk::gio::ActionMap>() {
                catalog::set_enabled(map, Id::MoveUp, room.up);
                catalog::set_enabled(map, Id::MoveDown, room.down);
            }
        }
    }

    // --- The dialog -----------------------------------------------------

    fn open_dialog(&mut self, open: Open, sender: &ComponentSender<Self>) {
        if self.open.is_some() {
            // One dialog at a time: the keys of the window reach this one
            // while it is open.
            self.dialog.focus_entry();
            return;
        }
        self.dialog.prepare(match &open {
            Open::New => None,
            Open::Rename { name, .. } => Some(name),
        });
        self.open = Some(open);
        let _ = sender.output(Output::Present);
    }

    /// Closes the dialog, if it is open. `AdwAlertDialog` answers its own
    /// closing with the close response, which comes back here as `Cancelled`:
    /// what is open is forgotten first, so that it is not closed twice.
    fn close_dialog(&mut self) {
        if self.open.is_some() {
            self.forget_dialog();
            self.dialog.close();
        }
    }

    /// The dialog is over: nothing is asked for it any more.
    fn forget_dialog(&mut self) {
        self.open = None;
        self.asking = None;
        self.shows_taken = false;
        self.asks.cancel();
    }

    /// The name that the folder of the dialog has now, if it is a rename.
    fn current_name(&self) -> Option<&str> {
        match &self.open {
            Some(Open::Rename { name, .. }) => Some(name),
            _ => None,
        }
    }

    /// What is typed, read against the folders that the screen knows.
    fn read_typed(&self) -> Typed {
        let itself = match &self.open {
            Some(Open::Rename { folder, .. }) => Some(*folder),
            _ => None,
        };
        let others: Vec<&str> = self
            .known
            .iter()
            .filter(|folder| Some(folder.id) != itself)
            .map(|folder| folder.title.as_str())
            .collect();
        naming::read(&self.dialog.typed(), self.current_name(), &others)
    }

    /// Whether Create or Rename can be pressed. A name that another folder has
    /// is said at once, in the dialog, and the button stays insensitive; what
    /// that sentence says goes away when the name stops being taken. The core
    /// has the last word.
    fn check(&mut self) {
        let typed = self.read_typed();
        // While the core is asked, the folder that has the name may be the one
        // that it is making: its answer says.
        let taken = self.asking.is_none() && typed == Typed::Taken;
        if taken {
            self.dialog.show_problem(Some(&words::exists()));
        } else if self.shows_taken {
            self.dialog.show_problem(None);
        }
        self.shows_taken = taken;
        self.dialog
            .set_ready(self.asking.is_none() && matches!(typed, Typed::Ready(_)));
    }

    /// The folder of a dialog that renames changed or went on the core's side:
    /// a name that was changed elsewhere is the one to compare with, and a
    /// folder that is gone has nothing to rename.
    fn follow_the_folder(&mut self) {
        let Some(Open::Rename { folder, name }) = &mut self.open else {
            return;
        };
        match self.known.iter().find(|known| known.id == *folder) {
            Some(known) => {
                if known.title != *name {
                    name.clone_from(&known.title);
                    self.check();
                }
            }
            None => self.close_dialog(),
        }
    }

    /// The core refused the name: the dialog is there with the text, to be fixed.
    fn show_refusal(&mut self, error: &FacadeError) {
        self.dialog.show_problem(Some(&problem_of(error)));
        self.shows_taken = false;
        self.check();
        self.dialog.focus_entry();
    }

    fn submit(&mut self, sender: &ComponentSender<Self>) {
        self.went = true;
        if self.asking.is_some() {
            return;
        }
        let Some(open) = self.open.clone() else {
            return;
        };
        let Typed::Ready(name) = self.read_typed() else {
            return;
        };
        let ticket = self.asks.ask();
        let core = &self.services.core;
        self.dialog.show_problem(None);
        self.asking = Some(match open {
            Open::New => {
                let task = core.create_folder(name);
                ask_while_wanted(sender, async move {
                    Input::Made(ticket, task.await.map(|_| ()))
                })
            }
            Open::Rename { folder, .. } => {
                let task = core.rename_folder(folder, name);
                ask_while_wanted(sender, async move {
                    Input::Made(ticket, task.await.map(|_| ()))
                })
            }
        });
        // Nothing to press while the core is asked.
        self.check();
    }
}
