// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Preferences, with the Instapaper account (TAR-073): connect with a personal
//! token (it goes to the keyring), turn the sync on and off, disconnect
//! (`preferences.md`, "Accounts").
//!
//! The root is the dialog; the window presents it for Preferences (Ctrl+,)
//! and for "Connect Instapaper Again", which opens it at Accounts. The page of
//! Accounts is its own component ([`accounts`]); the dialog tells it when it
//! closes, so that an attempt is given up and the token forgotten.

pub mod accounts;
pub mod custom_fonts;
pub mod reading;
pub mod web_search;

use relm4::adw::prelude::*;
use relm4::{
    adw, Component, ComponentController, ComponentParts, ComponentSender, Controller,
    SimpleComponent,
};

use crate::actions::catalog::Id;
use crate::contract::Services;

/// The page of Preferences the dialog opens on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    General,
    Accounts,
    Reading,
}

/// The dialog.
pub struct Preferences {
    page: Page,
    dialog: adw::PreferencesDialog,
    accounts: Controller<accounts::Accounts>,
}

/// What it takes to start it.
#[derive(Debug)]
pub struct Init {
    pub services: Services,
}

/// What it is told.
#[derive(Debug)]
pub enum Input {
    /// An action of this screen's was fired: Preferences, and Connect
    /// Instapaper Again (which opens at Accounts).
    Action(Id),
    /// Open on this page.
    Show(Page),
    /// Try Again was pressed in the toast of a connection that did not go
    /// through (`Notice::with_try_again`).
    TryAgain,
    /// The dialog closed (the screen's own wiring).
    Closed,
}

/// What it says.
#[derive(Debug)]
pub enum Output {
    /// The dialog is ready to show: the window presents it, on the page that
    /// the action asked for.
    Present,
    /// A connection begins, by the button, by Enter or by Try Again: what the
    /// toast on screen says of the last one is over, and the window closes it.
    Connecting,
}

#[relm4::component(pub)]
impl SimpleComponent for Preferences {
    type Init = Init;
    type Input = Input;
    type Output = Output;

    view! {
        adw::PreferencesDialog {}
    }

    fn init(
        init: Self::Init,
        root: Self::Root,
        sender: ComponentSender<Self>,
    ) -> ComponentParts<Self> {
        let services = init.services.clone();
        let accounts = accounts::Accounts::builder()
            .launch(accounts::Init {
                services: init.services,
            })
            .forward(sender.output_sender(), |accounts::Output::Connecting| {
                Output::Connecting
            });
        root.set_search_enabled(true);
        // The width is the default, 640.
        root.set_content_height(700);
        root.add(accounts.widget());
        // The pages of Stage 4 come after Accounts, each by its own hook.
        reading::attach(&root, &services);
        root.connect_closed({
            // By the channel: the dialog may outlive the component.
            let input = sender.input_sender().clone();
            move |_| {
                let _ = input.send(Input::Closed);
            }
        });
        let model = Self {
            page: Page::General,
            dialog: root.clone(),
            accounts,
        };
        let widgets = view_output!();
        ComponentParts { model, widgets }
    }

    fn update(&mut self, message: Self::Input, sender: ComponentSender<Self>) {
        match message {
            // Connect Instapaper… and Connect Instapaper Again open at Accounts.
            Input::Action(Id::ConnectInstapaper | Id::ConnectInstapaperAgain) => {
                self.present(Page::Accounts, &sender);
            }
            Input::Action(_) => self.present(Page::General, &sender),
            Input::Show(page) => self.present(page, &sender),
            // The same token, once more: the page reads it from its field.
            Input::TryAgain => self.accounts.emit(accounts::Input::TryAgain),
            Input::Closed => self.accounts.emit(accounts::Input::DialogClosed),
        }
    }
}

impl Preferences {
    fn present(&mut self, page: Page, sender: &ComponentSender<Self>) {
        self.page = page;
        // Accounts and Reading are built so far (the rest of General is not):
        // General opens on the first page there is.
        match page {
            Page::Accounts => self.dialog.set_visible_page_name("accounts"),
            Page::Reading => self.dialog.set_visible_page_name("reading"),
            Page::General => {}
        }
        self.accounts.emit(accounts::Input::Presenting);
        let _ = sender.output(Output::Present);
    }
}
