// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The search bar under the list's header (TAR-068; `shell.md`, "The
//! search"): Ctrl+F opens it, from Inbox it covers the whole library and from
//! another section only that one.

use relm4::{gtk, ComponentParts, ComponentSender, SimpleComponent};

use gtk::prelude::*;

use crate::window::layouts::keep_selection;

/// The bar and its entry.
pub struct SearchBar {
    open: bool,
    placeholder: String,
    /// A text to put in the entry the next time the view is drawn.
    text: std::cell::RefCell<Option<String>>,
}

/// What it takes to start it.
#[derive(Debug, Default)]
pub struct Init;

/// What it is told.
#[derive(Debug)]
pub enum Input {
    /// Ctrl+F or the Search button: open the bar, or close it if open and
    /// empty.
    Toggle,
    /// Opens the bar with the text it has: Ctrl+F on a search that a click on
    /// a result closed (`shell.md`, "The search": the text comes back).
    Open,
    /// Opens the bar with this text in the entry, and searches for it: an undo
    /// that returns to the search where the action happened.
    Text(String),
    /// What the placeholder says: "Search To Read", "Search Favorites",
    /// "Search Long Reads".
    Scope(String),
    /// Closes the bar and clears the entry (the section changed).
    Close,
    /// The bar opened or closed by itself: Esc in its entry, or a click on
    /// the button of the header. The model follows the widget, or the next
    /// Ctrl+F would flip a state that the widget no longer has.
    Mode(bool),
}

/// What it says.
#[derive(Debug)]
pub enum Output {
    /// The text changed; an empty text means no search.
    Query(String),
    /// The bar opened or closed.
    Open(bool),
}

#[relm4::component(pub)]
impl SimpleComponent for SearchBar {
    type Init = Init;
    type Input = Input;
    type Output = Output;

    view! {
        gtk::SearchBar {
            #[watch]
            set_search_mode: model.open,
            connect_search_mode_enabled_notify[sender] => move |bar| {
                // The bar may outlive the component by a moment when the
                // window is destroyed: nobody is left to tell then.
                let _ = sender.input_sender().send(Input::Mode(bar.is_search_mode()));
            },
            #[wrap(Some)]
            #[name = "entry"]
            set_child = &gtk::SearchEntry {
                #[watch]
                set_placeholder_text: Some(&model.placeholder),
                connect_search_changed[sender] => move |entry| {
                    let _ = sender.output(Output::Query(entry.text().to_string()));
                },
            },
        }
    }

    fn init(
        _init: Self::Init,
        root: Self::Root,
        sender: ComponentSender<Self>,
    ) -> ComponentParts<Self> {
        let model = Self {
            open: false,
            placeholder: String::new(),
            text: std::cell::RefCell::new(None),
        };
        let widgets = view_output!();
        // Esc in the entry closes the bar, and opening it focuses the entry.
        root.connect_entry(&widgets.entry);
        // The bar moves with the list between arrangements.
        keep_selection(&widgets.entry);
        ComponentParts { model, widgets }
    }

    fn post_view() {
        if let Some(text) = model.text.borrow_mut().take() {
            widgets.entry.set_text(&text);
        }
    }

    fn update(&mut self, message: Self::Input, sender: ComponentSender<Self>) {
        match message {
            Input::Toggle => self.open = !self.open,
            Input::Scope(placeholder) => self.placeholder = placeholder,
            Input::Open => self.open = true,
            Input::Text(text) => {
                self.open = true;
                *self.text.borrow_mut() = Some(text);
            }
            Input::Close => self.open = false,
            Input::Mode(open) => {
                self.open = open;
                let _ = sender.output(Output::Open(open));
            }
        }
    }
}
