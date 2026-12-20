// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The pictures of the whole window with the Preferences open, one for each
//! state of `design/screenshots/preferences/` that Stage 3 has (the Accounts
//! page), in the same size, state and style. They go to `_build/pictures/` as
//! `p077-preferences-...` and are put beside the approved ones by
//! `plans/TAR-077-a.md`. The dialog is part of the window's own picture.

use std::time::Duration;

use lectern_core::facade::account::Connection;
use lectern_core::facade::state::{Account, Status, Token};
use lectern_core::facade::testing::other_account;
use lectern_core::facade::undo::UndoKind;
use lectern_core::facade::FacadeError;
use relm4::{adw, gtk};

use super::*;
use crate::actions::catalog::Id;
use crate::contract::Notice;
use crate::testing::display::{run_for, wait_until, Look};
use crate::testing::fixture::Fixture;
use crate::testing::picture::{Shot, NARROW};
use crate::testing::widget_inspection::find_all_descendants_by_type;

const FAKE: &str = "fake-token-for-a-picture";
fn connected(sync: bool, token: Token) -> Status {
    status_with(|status| {
        status.account = Account::Connected {
            username: Some("helena.varga@example.org".to_owned()),
            sync,
            last_sync: Some(jiff::Timestamp::now() - jiff::SignedDuration::from_mins(2)),
            token,
        };
    })
}

fn kept(waiting: u64) -> Status {
    status_with(|status| {
        status.account = Account::Disconnected {
            username: Some("helena.varga@example.org".to_owned()),
            waiting,
        };
    })
}

fn nothing() -> Status {
    Status::nothing()
}

impl Scene {
    fn open_preferences(&self) {
        self.reading();
        self.shell.send_input(Msg::Action(Id::Preferences));
        wait_until("the dialog", || {
            find_all_descendants_by_type::<adw::PreferencesDialog>(&self.window)
                .iter()
                .any(gtk::prelude::WidgetExt::is_mapped)
        });
        self.quiet();
    }

    fn token(&self) -> adw::PasswordEntryRow {
        find_all_descendants_by_type::<adw::PasswordEntryRow>(&self.window)
            .into_iter()
            .find(gtk::prelude::WidgetExt::is_mapped)
            .expect("the token field")
    }

    fn button_row(&self, title: &str) -> adw::ButtonRow {
        find_all_descendants_by_type::<adw::ButtonRow>(&self.window)
            .into_iter()
            .find(|row| row.title() == title && row.is_mapped())
            .unwrap_or_else(|| panic!("the button {title}"))
    }

    /// Types a false token and presses Connect.
    fn connect_with(&self, token: &str) {
        self.token().set_text(token);
        self.quiet();
        self.button_row("Connect").activate();
    }

    fn shoot_at(&self, shot: Shot, name: &str, looks: &[Look]) {
        self.at(shot);
        // The approved narrow pictures have the list behind the dialog.
        self.shell
            .send_input(Msg::ShowPage(crate::contract::Page::List));
        self.quiet();
        self.shoot(name, looks);
    }
}

fn scene(status: Status) -> Scene {
    Scene::on(Fixture::with_mockup_library(), status, |_, _| {
        crate::contract::INBOX
    })
}

#[gtk::test]
#[ignore = "a picture on request"]
fn preferences_disconnected() {
    let scene = scene(nothing());
    scene.open_preferences();
    scene.shoot("preferences-accounts", &BOTH);
    scene.shoot_at(NARROW, "preferences-narrow-accounts", &BOTH);
}

#[gtk::test]
fn preferences_connected() {
    let scene = scene(connected(true, Token::Working));
    scene.open_preferences();
    scene.shoot("preferences-accounts-connected", &BOTH);
    scene.shoot_at(NARROW, "preferences-narrow-accounts-connected", &LIGHT);
}

#[gtk::test]
#[ignore = "a picture on request"]
fn preferences_expired() {
    let mut stopped = connected(true, Token::Refused);
    stopped.waiting = 5;
    let scene = scene(stopped);
    scene.open_preferences();
    scene.shoot("preferences-accounts-expired", &LIGHT);
}

#[gtk::test]
#[ignore = "a picture on request"]
fn preferences_refused() {
    let scene = scene(nothing());
    scene.script.on.connect.fail(FacadeError::InvalidToken);
    scene.open_preferences();
    scene.connect_with(FAKE);
    run_for(Duration::from_millis(600));
    scene.quiet();
    scene.shoot("preferences-accounts-refused", &LIGHT);
}

#[gtk::test]
#[ignore = "a picture on request"]
fn preferences_offline() {
    let scene = scene(nothing());
    scene.script.on.connect.fail(FacadeError::Offline);
    scene.open_preferences();
    scene.connect_with(FAKE);
    run_for(Duration::from_millis(600));
    scene.quiet();
    scene.shoot("preferences-accounts-offline", &DARK);
}

#[gtk::test]
#[ignore = "a picture on request"]
fn preferences_undo() {
    let scene = scene(kept(5));
    scene.open_preferences();
    let undo = scene.script.entry(UndoKind::Disconnect);
    // The real core knows no entry of the script: its Undo is still good.
    scene.script.on.can_undo.answer_with(|_| true);
    scene.shell.send_input(Msg::Notice(Notice::disconnected(
        "Instapaper disconnected",
        undo,
    )));
    scene.quiet();
    scene.shoot("preferences-accounts-undo", &DARK);
}

#[gtk::test]
#[ignore = "a picture on request"]
fn preferences_other_account() {
    let scene = scene(kept(5));
    let gate = scene.script.on.connect.hold();
    scene.open_preferences();
    scene.connect_with("fake-other-account");
    wait_until("the attempt", || gate.arrived() == 1);
    gate.answer(Connection::OtherAccount(other_account(
        "fake-other-account",
        "helena.varga@example.org",
        214,
        3,
    )));
    run_for(Duration::from_millis(600));
    scene.quiet();
    scene.shoot("preferences-other-account", &BOTH);
    scene.shoot_at(NARROW, "preferences-narrow-other-account", &DARK);
}

#[gtk::test]
#[ignore = "a picture on request"]
fn preferences_shortcuts() {
    let scene = scene(connected(true, Token::Working));
    scene.reading();
    scene.shell.send_input(Msg::Action(Id::KeyboardShortcuts));
    wait_until("the dialog", || {
        find_all_descendants_by_type::<adw::ShortcutsDialog>(&scene.window)
            .iter()
            .any(gtk::prelude::WidgetExt::is_mapped)
    });
    scene.quiet();
    scene.shoot("preferences-shortcuts", &BOTH);
    scene.shoot_at(NARROW, "preferences-narrow-shortcuts", &LIGHT);
}

#[gtk::test]
#[ignore = "a picture on request"]
fn preferences_save_popover() {
    let scene = scene(nothing());
    scene.reading();
    scene.shell.send_input(Msg::Action(Id::SaveArticle));
    wait_until("the popover", || !scene.open_popovers().is_empty());
    scene.quiet();
    scene.shoot_open("preferences-save-plain", &LIGHT);

    let scene = self::scene(connected(true, Token::Working));
    scene.reading();
    scene.shell.send_input(Msg::Action(Id::SaveArticle));
    wait_until("the popover", || !scene.open_popovers().is_empty());
    scene.quiet();
    let split = find_all_descendants_by_type::<adw::SplitButton>(&scene.window)
        .into_iter()
        .find(gtk::prelude::WidgetExt::is_mapped)
        .expect("the split button");
    split.popup();
    wait_until("the menu", || scene.open_popovers().len() == 2);
    scene.quiet();
    scene.shoot_open("preferences-save-menu", &BOTH);
}
