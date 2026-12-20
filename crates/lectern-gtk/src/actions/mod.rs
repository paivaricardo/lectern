// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The actions of an article (TAR-069): Archive and Move to Inbox, Favorite,
//! Delete, Open in Browser, Copy Link and More Actions, with their toasts.
//!
//! `catalog` is the contract (every action's name, label and key). `flow` is
//! the state machine that decides what a key does and in which order, with no
//! widget; the component below does what it says. The undo list is the
//! core's: this screen only says, with each toast, which entry it made, and
//! the window takes it back (`window::Window::on_undone`).
//!
//! `plans/TAR-069.md` has the orders of events that this screen survives.

pub mod catalog;
pub mod copy;
pub mod flow;
pub mod more;
pub mod reader;

/// The actions in the order in which they came here, which is the order of the
/// commands to the core, for the tests of the window.
#[cfg(test)]
pub(crate) mod seam {
    use std::cell::RefCell;

    use super::Id;

    thread_local! {
        pub static HEARD: RefCell<Vec<Id>> = const { RefCell::new(Vec::new()) };
    }

    pub fn heard() -> Vec<Id> {
        HEARD.with(|heard| heard.borrow().clone())
    }
}

#[cfg(test)]
mod pictures;
#[cfg(test)]
mod tests;

use std::time::Duration;

use gettextrs::gettext;
use lectern_core::facade::row::Row;
use lectern_core::facade::FacadeError;
use relm4::gtk::glib;
use relm4::{
    gtk, Component, ComponentController, ComponentParts, ComponentSender, Controller,
    SimpleComponent,
};

use gtk::prelude::*;

use crate::contract::{ItemId, Notice, OpenItem, Services, UndoId, View};
use crate::core::ask;
use crate::core::latest::{Latest, Ticket};
use crate::tags::{self, EditTags};

use catalog::Id;
use flow::{Command, Flow, Key, Said, Step, Turn};

/// How long a repeat of a key may wait for the one before it. A key that
/// waits longer is dropped: it must never fall on an article that the person
/// chose a long time after pressing it.
#[cfg(not(test))]
const HOLD: Duration = Duration::from_secs(2);
/// A test does not wait two seconds for it.
#[cfg(test)]
const HOLD: Duration = Duration::from_millis(150);

/// The group of item buttons: Archive, Favorite and Edit Tags.
///
/// Its root is a horizontal box. The reader puts it in its header, and moves
/// it to the bottom bar when the window is narrow. It holds the Edit Tags
/// button, which belongs to `tags`. More Actions is not here: it is a
/// component of its own ([`more::MoreActions`]) that stays in the header.
pub struct ItemActions {
    /// What the keys do, and when.
    flow: Flow,
    /// What the screen asks and listens with.
    services: Services,
    tags: Controller<EditTags>,
    /// The question of whether the open article has an address, which the two
    /// actions that need one depend on.
    addresses: Latest,
    /// Whether the article that is open has an address, once known.
    has_address: Option<(ItemId, bool)>,
    /// Where the browser's dialog hangs from, and the clipboard is.
    root: gtk::Box,
}

/// What it takes to start the group.
#[derive(Debug)]
pub struct Init {
    pub services: Services,
}

/// What the group is told.
#[derive(Debug)]
pub enum Input {
    /// The item the buttons act on, `None` when nothing is open. Archive
    /// shows Move to Inbox on an archived item, and Favorite its other icon.
    /// This is also what tells the buttons that the item changed under them
    /// (favorited from the list, archived on the phone): see
    /// `reader::Input::Update`.
    Item(Option<OpenItem>),
    /// An action of this screen's ([`Id::owner`] is `Owner::Actions`) was
    /// fired by a button, a menu or a key.
    Action(Id),
    /// Passed through to the Edit Tags button.
    Tags(tags::Input),
    /// The section that the list shows, and whether a search is open in it:
    /// an article that an action moves leaves the list only where the core
    /// says that it does not belong, and never from the results of a search.
    Showing { view: View, searching: bool },
    /// The person chose an article by hand: what waited is forgotten.
    Picked,
    /// The answer to [`Output::Left`] when the section does not have the
    /// article, which stays open.
    Stayed(ItemId),

    // What follows is this screen's own wiring: nobody outside sends it.
    /// The core answered a command: its undo, `None` if nothing changed.
    Answered(Turn, Result<Option<UndoId>, FacadeError>),
    /// The core answered where the article is now.
    Placed(Turn, Box<Result<Row, FacadeError>>),
    /// A key waited for too long.
    Stale(u64),
    /// Whether the article has an address, asked when it was opened.
    Known(Ticket, ItemId, Box<Result<Row, FacadeError>>),
    /// The address that Open in Browser or Copy Link asked for.
    Wanted(Want, Box<Result<Row, FacadeError>>),
}

/// What an address is asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Want {
    Open,
    Copy,
}

/// What the group says.
#[derive(Debug)]
pub enum Output {
    /// The article left the list it was in: select the next one (shell.md,
    /// "One place at a time").
    Left(ItemId),
    /// An action became possible or impossible: enable or disable it.
    Enabled(Id, bool),
    /// A like was done and has this entry on the Undo list. It has no toast to
    /// carry the entry, so the window notes where it happened from this.
    Liked(UndoId),
    /// Ctrl+Z, after the commands that came before it were sent to the core.
    Undo,
}

#[relm4::component(pub)]
impl SimpleComponent for ItemActions {
    type Init = Init;
    type Input = Input;
    type Output = Output;

    view! {
        gtk::Box {
            set_orientation: gtk::Orientation::Horizontal,
            set_spacing: 6,

            // What changes with the article (icon, tooltip, name) is set in
            // `post_view`, only when it differs: GTK draws an icon again each
            // time it is set, even with the same name, and the Broadway
            // server of the tests does not survive that at every message.
            #[name = "archive_button"]
            gtk::Button {
                set_action_name: Some(&Id::Archive.detailed_name()),
            },
            #[name = "favorite_button"]
            gtk::Button {
                // On and off, as the mockup has it: without it a screen reader
                // hears the same "Favorite" before and after L.
                set_accessible_role: gtk::AccessibleRole::ToggleButton,
                set_action_name: Some(&Id::Favorite.detailed_name()),
                set_tooltip_markup: Some(&Id::Favorite.tooltip_markup(false)),
                update_property: &[gtk::accessible::Property::Label(&Id::Favorite.name(false))],
            },
            append: model.tags.widget(),
        }
    }

    fn post_view() {
        model.set_item_buttons(widgets);
    }

    fn init(
        init: Self::Init,
        root: Self::Root,
        _sender: ComponentSender<Self>,
    ) -> ComponentParts<Self> {
        let tags = EditTags::builder()
            .launch(tags::Init {
                services: init.services.clone(),
            })
            .detach();
        let model = Self {
            flow: Flow::new(crate::contract::INBOX),
            services: init.services,
            tags,
            addresses: Latest::default(),
            has_address: None,
            root: root.clone(),
        };
        let widgets = view_output!();
        // The first state of the buttons: the same code as every change.
        model.set_item_buttons(&widgets);
        ComponentParts { model, widgets }
    }

    fn update(&mut self, message: Self::Input, sender: ComponentSender<Self>) {
        match message {
            Input::Item(item) => {
                // The popover of Edit Tags edits the tags of the open article.
                self.tags.emit(tags::Input::Item(item.map(|item| item.id)));
                let steps = self.flow.open(item);
                self.apply(steps, &sender);
                self.learn_address(item, &sender);
            }
            Input::Tags(message) => self.tags.emit(message),
            Input::Showing { view, searching } => self.flow.showing(view, searching),
            Input::Picked => self.flow.picked(),
            Input::Stayed(item) => {
                let steps = self.flow.stayed(item);
                self.apply(steps, &sender);
            }
            Input::Action(id) => self.on_action(id, &sender),
            Input::Answered(turn, answer) => {
                let steps = self.flow.answered(turn, answer);
                self.apply(steps, &sender);
            }
            Input::Placed(turn, row) => {
                let steps = self.flow.read(turn, &row);
                self.apply(steps, &sender);
            }
            Input::Stale(hold) => self.flow.stale(hold),
            Input::Known(ticket, item, row) => self.known(ticket, item, &row, &sender),
            Input::Wanted(want, row) => self.wanted(want, &row),
        }
    }
}

impl ItemActions {
    /// The icon, tooltip and name of the buttons for the article that is open,
    /// set only when they differ from what the buttons show.
    fn set_item_buttons(&self, widgets: &ItemActionsWidgets) {
        let archived = self.archived();
        let icon = Id::Archive.icon(archived).unwrap_or_default();
        if widgets.archive_button.icon_name().as_deref() != Some(icon) {
            widgets.archive_button.set_icon_name(icon);
            widgets
                .archive_button
                .set_tooltip_markup(Some(&Id::Archive.tooltip_markup(archived)));
            widgets
                .archive_button
                .update_property(&[gtk::accessible::Property::Label(
                    &Id::Archive.name(archived),
                )]);
        }
        let star = if self.liked() {
            "starred-symbolic"
        } else {
            "star-symbolic"
        };
        if widgets.favorite_button.icon_name().as_deref() != Some(star) {
            widgets.favorite_button.set_icon_name(star);
            widgets
                .favorite_button
                .update_state(&[gtk::accessible::State::Pressed(if self.liked() {
                    gtk::AccessibleTristate::True
                } else {
                    gtk::AccessibleTristate::False
                })]);
        }
    }

    /// Whether the open item is archived: the button then moves it to Inbox.
    fn archived(&self) -> bool {
        self.flow.item().is_some_and(|item| item.archived)
    }

    fn liked(&self) -> bool {
        self.flow.item().is_some_and(|item| item.liked)
    }

    fn on_action(&mut self, id: Id, sender: &ComponentSender<Self>) {
        #[cfg(test)]
        seam::HEARD.with(|heard| heard.borrow_mut().push(id));
        if let Some(key) = Key::of(id) {
            let steps = self.flow.press(key);
            self.apply(steps, sender);
            return;
        }
        if id == Id::Undo {
            let _ = sender.output(Output::Undo);
            return;
        }
        let want = match id {
            Id::OpenInBrowser => Want::Open,
            Id::CopyLink => Want::Copy,
            _ => return,
        };
        // The address is asked at the moment of the key, for the article that
        // is open then: whatever the screen believed of it before, the person
        // gets the article that they saw.
        let Some(item) = self.flow.item() else {
            return;
        };
        let row = self.services.core.item(item.id);
        ask(
            sender,
            async move { Input::Wanted(want, Box::new(row.await)) },
        );
    }

    /// Does what the flow says, in order.
    fn apply(&self, steps: Vec<Step>, sender: &ComponentSender<Self>) {
        for step in steps {
            match step {
                Step::Do {
                    turn,
                    item,
                    command,
                } => self.run(turn, item, command, sender),
                Step::Read { turn, item } => {
                    let row = self.services.core.item(item);
                    ask(
                        sender,
                        async move { Input::Placed(turn, Box::new(row.await)) },
                    );
                }
                Step::Say(said) => self.services.toasts.show(notice(said)),
                Step::Liked(undo) => {
                    let _ = sender.output(Output::Liked(undo));
                }
                Step::Fail(error) => self.services.toasts.error(&error),
                Step::Left(item) => {
                    let _ = sender.output(Output::Left(item));
                }
                Step::Hold(hold) => {
                    let input = sender.input_sender().clone();
                    relm4::spawn_local(async move {
                        glib::timeout_future(HOLD).await;
                        let _ = input.send(Input::Stale(hold));
                    });
                }
            }
        }
    }

    /// Asks the core, for the article that the key was pressed for.
    fn run(&self, turn: Turn, item: ItemId, command: Command, sender: &ComponentSender<Self>) {
        let core = &self.services.core;
        match command {
            Command::Move(to) => {
                let task = core.move_to(item, to);
                ask(sender, async move { Input::Answered(turn, task.await) });
            }
            Command::Like(liked) => {
                let task = core.set_liked(item, liked);
                ask(sender, async move { Input::Answered(turn, task.await) });
            }
            Command::Delete => {
                let task = core.delete(item);
                ask(sender, async move {
                    Input::Answered(turn, task.await.map(Some))
                });
            }
        }
    }

    /// Asks whether the article that was just opened has an address, so that
    /// Open in Browser and Copy Link are insensitive when it has none. What is
    /// known of the same article is not asked again.
    fn learn_address(&mut self, item: Option<OpenItem>, sender: &ComponentSender<Self>) {
        let Some(item) = item else {
            // A question in the air is about an article that is not open.
            self.addresses.cancel();
            self.has_address = None;
            return;
        };
        if let Some((known, has)) = self.has_address {
            if known == item.id {
                Self::enable_address(has, sender);
                return;
            }
        }
        self.has_address = None;
        let ticket = self.addresses.ask();
        let row = self.services.core.item(item.id);
        ask(sender, async move {
            Input::Known(ticket, item.id, Box::new(row.await))
        });
    }

    fn known(
        &mut self,
        ticket: Ticket,
        item: ItemId,
        row: &Result<Row, FacadeError>,
        sender: &ComponentSender<Self>,
    ) {
        // The answer of an article that is no longer open is dropped.
        if !self.addresses.is_current(ticket) {
            return;
        }
        // An article that cannot be read keeps its buttons: the person is
        // told by the reader.
        if let Ok(row) = row {
            let has = row.item.url.is_some();
            self.has_address = Some((item, has));
            Self::enable_address(has, sender);
        }
    }

    fn enable_address(has: bool, sender: &ComponentSender<Self>) {
        for id in [Id::OpenInBrowser, Id::CopyLink] {
            let _ = sender.output(Output::Enabled(id, has));
        }
    }

    fn wanted(&self, want: Want, row: &Result<Row, FacadeError>) {
        let row = match row {
            Ok(row) => row,
            Err(error) => return self.services.toasts.error(error),
        };
        let Some(address) = row.item.url.as_deref() else {
            self.services
                .toasts
                .show(Notice::plain(gettext("This article has no web address")));
            return;
        };
        match want {
            Want::Open => self.open_in_browser(address),
            Want::Copy => {
                copy::copy(&self.root, address);
                self.services
                    .toasts
                    .show(Notice::plain(gettext("Link copied")));
            }
        }
    }

    /// The one way to the browser is the window's: it checks the address and
    /// says its own failures.
    fn open_in_browser(&self, address: &str) {
        let window = self
            .root
            .root()
            .and_downcast::<gtk::Window>()
            .unwrap_or_else(gtk::Window::new);
        crate::window::browser::open(&window, address, &self.services.toasts);
    }
}

/// The toast of an action, in the words of `shell.md` ("One place at a time"
/// and the mockup): plain text, with the Undo of the entry the core made.
fn notice(said: Said) -> Notice {
    match said {
        Said::Archived(undo) => Notice::with_undo(gettext("Article archived"), undo),
        Said::MovedToInbox(undo) => Notice::with_undo(gettext("Article moved to Inbox"), undo),
        Said::Deleted(undo) => Notice::with_undo(gettext("Article deleted"), undo),
    }
}
