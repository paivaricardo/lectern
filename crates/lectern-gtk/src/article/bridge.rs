// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The provisional bridge of the reader (TAR-075): the text of a downloaded
//! article, drawn from its Markdown with GTK widgets, until the definitive
//! reader of Stage 4 (`WebKitGTK` with foliate-js) takes its place.
//!
//! The bridge draws and nothing more: no new typography, no search in the
//! article, no special selection. What it does not know it turns into text.
//! Images come from the core's cache, never straight from the network.

use relm4::{gtk, ComponentParts, ComponentSender, SimpleComponent};

use gtk::prelude::*;

use crate::contract::Services;
use lectern_core::library::types::Content;

/// The scrolled text.
pub struct Bridge {
    document: Option<Box<Content>>,
    /// What it asks the core for: the images of the text come from the cache
    /// (`core.image(address)`), never from the network.
    #[expect(dead_code, reason = "the bridge asks for the images (TAR-075)")]
    services: Services,
}

/// What it takes to start it.
#[derive(Debug)]
pub struct Init {
    pub services: Services,
}

/// What it is told.
#[derive(Debug)]
pub enum Input {
    /// The article to draw, and the place to go to: a fraction from 0 to 1
    /// of the text, the first visible line (`reader.md`, "Progress"), not
    /// pixels.
    Show {
        document: Box<Content>,
        #[expect(dead_code, reason = "the bridge scrolls to it (TAR-075)")]
        place: Option<f64>,
    },
    /// Nothing is open.
    Clear,
}

/// What it says.
#[derive(Debug)]
pub enum Output {
    /// How far the person got, in two fractions of the text from 0 to 1
    /// (`record_progress(item, place, seen)`): `place`, the first visible line,
    /// is where to come back to; `seen`, the last visible line, is the most
    /// that was seen. `seen` at 1 is "Finished": there is no message of its
    /// own for the end of the text.
    Position { place: f64, seen: f64 },
    /// A link was pressed; the address is the text's own, to open in the
    /// browser after the check of `check_web_address`.
    Link(String),
}

#[relm4::component(pub)]
impl SimpleComponent for Bridge {
    type Init = Init;
    type Input = Input;
    type Output = Output;

    view! {
        gtk::ScrolledWindow {
            set_hexpand: true,
            set_vexpand: true,
            #[watch]
            set_visible: model.document.is_some(),
        }
    }

    fn init(
        init: Self::Init,
        root: Self::Root,
        _sender: ComponentSender<Self>,
    ) -> ComponentParts<Self> {
        let model = Self {
            document: None,
            services: init.services,
        };
        let widgets = view_output!();
        ComponentParts { model, widgets }
    }

    fn update(&mut self, message: Self::Input, _sender: ComponentSender<Self>) {
        match message {
            Input::Show { document, .. } => self.document = Some(document),
            Input::Clear => self.document = None,
        }
    }
}
