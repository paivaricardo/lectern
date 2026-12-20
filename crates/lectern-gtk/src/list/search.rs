// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The search bar under the list's header (TAR-068; `shell.md`, "The
//! search"): Ctrl+F opens it, from Inbox it covers the whole library and from
//! another section only that one. What it finds is `finding.rs`.
//!
//! The bar waits for a pause in the typing before it says the text changed
//! ([`PAUSE`]): a search cannot be stopped once the library is at it, so one
//! is not made for each letter. The entry's own `search-changed` is not used:
//! it says at once when the text becomes empty, which is what typing over a
//! selection does for a moment.

use std::cell::RefCell;
use std::rc::Rc;

use relm4::{gtk, ComponentParts, ComponentSender, SimpleComponent};

use gtk::prelude::*;

use crate::window::layouts::keep_selection;

/// How long the typing must stop, in milliseconds, before the text counts.
pub const PAUSE: u64 = 250;

/// The bar and its entry. Whether it is open, and the text, are the widgets'
/// own: a copy of them here, told of by messages, would put back an older
/// state when two of them come together (an undo closes the bar and opens it
/// with a text in one go), and each would undo the other for ever.
pub struct SearchBar {
    bar: gtk::SearchBar,
    entry: gtk::SearchEntry,
    pause: Pause,
    placeholder: String,
}

/// Selects the whole text of `entry`, now and once more after what is already
/// queued for it: in the narrow window its page has just come back, with the
/// cursor that it had ([`keep_selection`]). Not over something that was typed
/// in between.
fn select_the_text(entry: &gtk::SearchEntry) {
    entry.select_region(0, -1);
    let (entry, text) = (entry.clone(), entry.text());
    gtk::glib::idle_add_local_once(move || {
        if entry.text() == text {
            entry.select_region(0, -1);
        }
    });
}

/// The wait for the typing to stop, while there is one.
#[derive(Clone, Default)]
struct Pause(Rc<RefCell<Option<gtk::glib::SourceId>>>);

impl Pause {
    /// Waits, from now, and then calls `then`.
    fn start(&self, then: impl FnOnce() + 'static) {
        self.end();
        let slot = Rc::clone(&self.0);
        let source =
            gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(PAUSE), move || {
                slot.borrow_mut().take();
                then();
            });
        *self.0.borrow_mut() = Some(source);
    }

    /// Stops waiting. Whether something was waited for.
    fn end(&self) -> bool {
        let waiting = self.0.borrow_mut().take();
        waiting.map(gtk::glib::SourceId::remove).is_some()
    }
}

/// What it takes to start it.
#[derive(Debug, Default)]
pub struct Init;

/// What it is told.
#[derive(Debug)]
pub enum Input {
    /// Ctrl+F: opens the bar; with the bar open and the keyboard elsewhere it
    /// takes the keyboard to the entry, with the text selected; with the
    /// keyboard in the entry it closes the bar (`shell.md`, "The search").
    Shortcut,
    /// Opens the bar with the text it has: Ctrl+F on a search that a click on
    /// a result closed (`shell.md`, "The search": the text comes back).
    Open,
    /// Opens the bar with this text in the entry, and searches for it at once:
    /// an undo that returns to the search where the action happened.
    Text(String),
    /// What the placeholder says: "Search To Read", "Search Favorites",
    /// "Search Long Reads".
    Scope(String),
    /// Closes the bar (the section changed); the bar clears the entry as it closes.
    Close,
    /// Enter in the entry: the text counts now, with no more waiting, and the
    /// person means to go to what it finds.
    Enter,
}

/// What it says.
#[derive(Debug)]
pub enum Output {
    /// The text is another one, and counts when the typing pauses: what was
    /// asked about the text before it is not wanted any more.
    Typing,
    /// The text to search for; an empty text means no search.
    Query(String),
    /// The bar opened or closed.
    Open(bool),
    /// Enter in the entry: the person means to go to the results.
    Down,
}

#[relm4::component(pub)]
impl SimpleComponent for SearchBar {
    type Init = Init;
    type Input = Input;
    type Output = Output;

    view! {
        gtk::SearchBar {
            connect_search_mode_enabled_notify[sender] => move |bar| {
                // The bar may outlive the component by a moment when the
                // window is destroyed: nobody is left to tell then.
                let _ = sender.output(Output::Open(bar.is_search_mode()));
            },
            #[wrap(Some)]
            #[name = "entry"]
            set_child = &gtk::SearchEntry {
                // The whole width of the pane, as `shell.md` draws it.
                set_hexpand: true,
                #[watch]
                set_placeholder_text: Some(&model.placeholder),
                // A placeholder is not a name: a screen reader needs one, and
                // it is the same words, which say where the search looks.
                #[watch]
                update_property: &[gtk::accessible::Property::Label(&model.name())],
                connect_next_match[sender] => move |_| {
                    let _ = sender.input_sender().send(Input::Enter);
                },
                connect_activate[sender] => move |_| {
                    let _ = sender.input_sender().send(Input::Enter);
                },
            },
        }
    }

    fn init(
        _init: Self::Init,
        root: Self::Root,
        sender: ComponentSender<Self>,
    ) -> ComponentParts<Self> {
        let mut model = Self {
            bar: root.clone(),
            entry: gtk::SearchEntry::new(),
            pause: Pause::default(),
            placeholder: String::new(),
        };
        let widgets = view_output!();
        model.entry = widgets.entry.clone();
        // The text counts when the typing pauses.
        widgets.entry.connect_changed({
            let sender = sender.clone();
            let pause = model.pause.clone();
            move |entry| {
                let _ = sender.output(Output::Typing);
                let entry = entry.clone();
                let sender = sender.clone();
                pause.start(move || {
                    let _ = sender.output(Output::Query(entry.text().to_string()));
                });
            }
        });
        // Esc in the entry closes the bar, and opening it focuses the entry.
        root.connect_entry(&widgets.entry);
        // The bar moves with the list between arrangements.
        keep_selection(&widgets.entry);
        ComponentParts { model, widgets }
    }

    fn update(&mut self, message: Self::Input, sender: ComponentSender<Self>) {
        match message {
            // The bar gives the keyboard to the entry when it opens.
            Input::Shortcut => {
                if self.bar.is_search_mode() && !self.typing() {
                    self.entry.grab_focus();
                    select_the_text(&self.entry);
                } else {
                    self.bar.set_search_mode(!self.bar.is_search_mode());
                }
            }
            Input::Scope(placeholder) => self.placeholder = placeholder,
            Input::Open => self.bar.set_search_mode(true),
            Input::Text(text) => {
                self.bar.set_search_mode(true);
                self.entry.set_text(&text);
                self.pause.end();
                let _ = sender.output(Output::Query(text));
            }
            Input::Close => self.bar.set_search_mode(false),
            Input::Enter => {
                if self.pause.end() {
                    let _ = sender.output(Output::Query(self.entry.text().to_string()));
                }
                let _ = sender.output(Output::Down);
            }
        }
    }
}

impl SearchBar {
    /// What the entry is called: where the search looks, or "Search" before
    /// that is known.
    fn name(&self) -> String {
        if self.placeholder.is_empty() {
            crate::actions::catalog::Id::Search.label()
        } else {
            self.placeholder.clone()
        }
    }

    /// Whether the keyboard is in the entry.
    fn typing(&self) -> bool {
        self.entry
            .root()
            .and_then(|root| root.focus())
            .is_some_and(|now| now.is_ancestor(&self.entry) || now == self.entry)
    }

    /// The entry: it is on screen for as long as there is a search.
    pub fn entry(&self) -> &gtk::SearchEntry {
        &self.entry
    }
}

#[cfg(test)]
mod tests;
