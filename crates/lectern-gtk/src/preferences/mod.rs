// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Preferences, with the Instapaper account (TAR-073): connect with an
//! e-mail and a password (the token goes to the keyring), turn the sync on
//! and off, sign out (`preferences.md`, "Accounts").
//!
//! The root is the dialog; the window presents it for Preferences (Ctrl+,)
//! and for "Connect Instapaper Again", which opens it at Accounts.

use relm4::{adw, ComponentParts, ComponentSender, SimpleComponent};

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
    /// What the screen asks and listens with (TAR-073): the account, the
    /// switch of the sync, the interval.
    #[expect(dead_code, reason = "the preferences ask the core (TAR-073)")]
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
    /// An action of this screen's was fired: Preferences, and Connect
    /// Instapaper Again (which opens at Accounts).
    Action(Id),
    /// Open on this page.
    Show(Page),
    /// Try Again was pressed in the toast of a connection that did not go
    /// through (`Notice::with_try_again`).
    TryAgain,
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
        _sender: ComponentSender<Self>,
    ) -> ComponentParts<Self> {
        let model = Self {
            page: Page::General,
            services: init.services,
        };
        let widgets = view_output!();
        ComponentParts { model, widgets }
    }

    fn update(&mut self, message: Self::Input, sender: ComponentSender<Self>) {
        match message {
            // Connect Instapaper… and Connect Instapaper Again open at Accounts.
            Input::Action(Id::ConnectInstapaper | Id::ConnectInstapaperAgain) => {
                self.page = Page::Accounts;
                let _ = sender.output(Output::Present);
            }
            Input::Action(_) => {
                self.page = Page::General;
                let _ = sender.output(Output::Present);
            }
            Input::Show(page) => {
                self.page = page;
                let _ = sender.output(Output::Present);
            }
            // TAR-073: the same token, once more.
            Input::TryAgain => {}
        }
    }
}
