// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The orders that nobody plans: what the person does at the wrong moment, and
//! nothing is lost, sent twice or sent to the wrong account.

use super::*;
use lectern_core::instapaper::types::{User, UserId};
use lectern_core::secrets::Secret;

impl Tour {
    /// Presses the row of Preferences that is called so.
    fn press_in_preferences(&self, title: &str) {
        let dialog = self.shell.model().preferences.widget().clone();
        find_all_descendants_by_type::<adw::ButtonRow>(&dialog)
            .into_iter()
            .find(|row| row.title() == title)
            .unwrap_or_else(|| panic!("no {title:?}"))
            .emit_by_name::<()>("activated", &[]);
    }

    fn disconnect(&self) {
        self.shell.send_input(Msg::Action(Id::Preferences));
        let dialog = self.shell.model().preferences.widget().clone();
        self.wait("the dialog", |_| dialog.is_mapped());
        self.press_in_preferences("Disconnect");
        self.wait("the toast of the disconnect", |it| {
            it.toast().as_deref() == Some("Instapaper disconnected")
        });
    }

    fn save_address(&self, address: &str) {
        press(Key::n, CTRL);
        self.wait("the field of the address", |it| {
            GtkWindowExt::focus(&it.window).is_some_and(|focus| focus.is::<gtk::Text>())
        });
        Self::type_text(address);
        press(Key::Return, NONE);
    }

    /// The changes that the server was told since the last look, in no order.
    fn told_changes(&self) -> Vec<String> {
        let mut sent: Vec<_> = changes(&self.told()).into_iter().cloned().collect();
        sent.sort();
        sent
    }

    fn all_sent(&self) {
        self.wait("the changes to go", |it| {
            it.core.status().waiting == 0 && it.idle()
        });
        settle();
    }
}

fn sorted(mut what: Vec<String>) -> Vec<String> {
    what.sort();
    what
}

#[gtk::test]
fn the_changes_that_wait_for_one_account_never_go_to_another() {
    let tour = Tour::connected();
    tour.told();
    let second = tour.world.fake.add_account(
        User {
            id: UserId(2),
            username: "second@example.com".to_owned(),
            premium: false,
        },
        Secret::new(OTHER_TOKEN),
    );
    second.add_bookmark(NewBookmark::url("https://second.example.org/one").title(OTHER));
    let before = format!("{:?}", tour.world.fake.bookmarks());
    let seconds = format!("{:?}", second.bookmarks());
    tour.network(false);
    tour.select(RIVER);
    tour.key_toast(Key::a, NONE, "Article archived");
    tour.select(TIDE);
    tour.key_toast(Key::Delete, NONE, "Article deleted");
    tour.save_address("https://example.org/not-yet-sent");
    tour.wait("the toast", |it| {
        it.toast().as_deref() == Some("Article saved")
    });
    assert_eq!(tour.core.status().waiting, 3);
    tour.disconnect();
    tour.network(true);
    tour.world.fake.advance(Duration::from_secs(60));
    let dialog = tour.shell.model().preferences.widget().clone();
    let field: adw::PasswordEntryRow = find_descendant_by_type(&dialog).expect("the token field");
    field.set_text(OTHER_TOKEN);
    settle();
    tour.press_in_preferences("Connect");
    tour.wait("the question", |_| the_alert().is_some());
    let alert = the_alert().expect("the question");
    assert!(alert
        .body()
        .contains("2 changes that were not sent yet will be lost."));
    alert.emit_by_name::<()>("response", &[&"replace"]);
    tour.wait("the new account", |it| {
        it.titles().iter().any(|title| title == OTHER) && it.synced()
    });
    tour.wait("the cycle to end", Tour::idle);
    if let Some(alert) = the_alert() {
        alert.emit_by_name::<()>("response", &[&"keep"]);
    }
    tour.close_preferences();
    tour.all_sent();
    assert_eq!(tour.told_changes(), Vec::<String>::new());
    assert_eq!(format!("{:?}", tour.world.fake.bookmarks()), before);
    assert_eq!(format!("{:?}", second.bookmarks()), seconds);
    assert_eq!(
        tour.titles().len(),
        2,
        "the second's, and the one only here"
    );
}

#[gtk::test]
fn a_token_refused_before_the_push_keeps_every_change_for_the_new_one() {
    let tour = Tour::connected();
    tour.told();
    let river = tour.id(RIVER);
    let (river_bookmark, tide_bookmark) = (remote(&tour, RIVER), remote(&tour, TIDE));
    tour.network(false);
    tour.select(RIVER);
    tour.key_toast(Key::a, NONE, "Article archived");
    tour.select(TIDE);
    tour.key_toast(Key::Delete, NONE, "Article deleted");
    tour.world.fake.advance(Duration::from_secs(11));
    tour.world
        .fake
        .revoke_token(&Secret::new(FakeInstapaper::TOKEN));
    tour.network(true);
    tour.wait("the token to be refused", |it| {
        it.status_lines().first().map(String::as_str) == Some("Instapaper needs a new token")
    });
    tour.wait("the cycle to end", Tour::idle);
    assert_eq!(
        tour.status_lines(),
        ["Instapaper needs a new token", "2 changes wait to be sent"]
    );
    assert!(tour.row(river).expect("there").item.archived);
    tour.told();
    tour.world
        .fake
        .accept_token(Secret::new("a-new-fake-token-0123456789"));
    tour.connect("a-new-fake-token-0123456789");
    tour.wait("synced again", |it| it.synced() && it.idle());
    tour.close_preferences();
    tour.all_sent();
    assert_eq!(
        tour.told_changes(),
        sorted(vec![
            format!("archive {river_bookmark}"),
            format!("delete {tide_bookmark}")
        ])
    );
    assert_eq!(tour.shelves().inbox, shelf(&[LIGHTHOUSE, COAST]));
}

#[gtk::test]
fn a_saved_article_takes_the_title_that_the_answer_brings() {
    let tour = Tour::connected();
    tour.told();
    tour.on_another_device(async |phone| {
        let request = lectern_core::instapaper::types::SaveRequest {
            url: Some("https://example.org/known".to_owned()),
            title: Some("A title that Instapaper has".to_owned()),
            ..Default::default()
        };
        phone.save_bookmark(&request).await.expect("saved");
    });
    let id = tour
        .world
        .fake
        .bookmarks()
        .iter()
        .map(|b| b.id)
        .max()
        .expect("one");
    tour.world
        .fake
        .set_parse(id, parse_of("A title that Instapaper has", 40));
    // The text takes its time: the title is not the one that comes with it.
    let mut held = tour.world.fake.hold_next(Endpoint::ParseBookmark);
    tour.save_address("https://example.org/known");
    tour.wait("the toast", |it| {
        it.toast().as_deref() == Some("Article saved")
    });
    tour.world.fake.advance(Duration::from_secs(11));
    tour.world.runtime.block_on(async { held.arrived().await });
    tour.wait("the title", |it| {
        it.titles()[0] == "A title that Instapaper has"
    });
    let told = tour.told();
    assert!(!told.contains(&"pull".to_owned()), "a push alone: {told:?}");
    held.release();
    tour.all_sent();
}
