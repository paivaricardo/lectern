// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The Accounts page, on a scripted door, in the dialog that the window
//! presents. One test for each state of the table of `preferences.md` and one
//! for each rule: the button that waits, the dialog that closes in the middle,
//! the answer that comes late, the refusal, offline, the server that does not
//! answer, a keyring that is locked or missing, and an account that is not the
//! one before.
//!
//! The tokens in here are false values, the door is scripted and nothing
//! reaches the network.

use std::sync::Arc;

use lectern_core::facade::account::{Connection, Disconnected};
use lectern_core::facade::state::{Activity, Network, Problem, Token};
use lectern_core::facade::testing::{other_account, unsynced};
use lectern_core::facade::undo::UndoKind;
use lectern_core::instapaper::ApiError;
use lectern_core::library::types::ItemId;
use lectern_core::net::RequestFailure;
use lectern_core::secrets::SecretError;
use relm4::ComponentController;

use super::*;
use crate::contract::Button;
use crate::preferences::{self, Preferences};
use crate::testing::display::{press, start_application, wait_until};
use crate::testing::fixture::{Fixture, Notices};
use crate::testing::scripted::{Gate, QuestionAsked, Script};
use crate::testing::widget_inspection::find_label_containing_text;
use crate::testing::ComponentTester;

mod pictures;

/// A token that no account has.
const FAKE: &str = "fake-token-for-a-test";

/// The dialog of the Preferences, open on Accounts over a window, with a
/// scripted core.
struct Rig {
    preferences: ComponentTester<Preferences>,
    window: adw::ApplicationWindow,
    notices: Notices,
    script: Arc<Script>,
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.preferences.widget().force_close();
        self.window.destroy();
    }
}

fn rig() -> Rig {
    rig_with(Status::nothing())
}

fn rig_with(status: Status) -> Rig {
    start_application();
    let fixture = Fixture::new();
    let (core, script) = fixture.scripted();
    *script.status.lock().expect("a lock") = Some(status);
    let (toasts, notices) = Notices::collect();
    let preferences = ComponentTester::<Preferences>::launch_keeping(
        preferences::Init {
            services: Services { core, toasts },
        },
        fixture,
    );
    let window = adw::ApplicationWindow::new(&start_application());
    window.present();
    wait_until("the window", || window.is_mapped());
    preferences.send_input(preferences::Input::Show(preferences::Page::Accounts));
    preferences.widget().present(Some(&window));
    wait_until("the dialog", || preferences.widget().is_mapped());
    let rig = Rig {
        preferences,
        window,
        notices,
        script,
    };
    wait_until("the page", || rig.page().is_mapped());
    crate::testing::display::wait_for_frames(&rig.window, 2);
    rig.settle();
    rig
}

impl Rig {
    fn settle(&self) {
        self.preferences.process_events();
        // The spinner of a connection under way never lets the loop go quiet,
        // so the quiet loop is not waited for while it turns: what a test
        // needs after that, it waits for with `wait_until`.
        if self.with(|accounts| accounts.spinner.is_mapped()) {
            crate::testing::display::run_for(std::time::Duration::from_millis(60));
        } else {
            crate::testing::display::settle();
        }
    }

    /// The page, as the dialog holds it.
    fn page(&self) -> adw::PreferencesPage {
        self.preferences.model().accounts.widget().clone()
    }

    fn with<R>(&self, read: impl FnOnce(&Accounts) -> R) -> R {
        let preferences = self.preferences.model();
        let accounts = preferences.accounts.model();
        read(&accounts)
    }

    fn send(&self, input: Input) {
        self.preferences.model().accounts.emit(input);
        self.settle();
    }

    /// The core says its state is now `status`, as it does with an event.
    fn status(&self, status: Status) {
        *self.script.status.lock().expect("a lock") = Some(status.clone());
        self.send(Input::Core(Event::Status(status)));
    }

    /// What the core will say its state is when it is asked.
    fn will_be(&self, status: Status) {
        *self.script.status.lock().expect("a lock") = Some(status);
    }

    fn type_token(&self, text: &str) {
        self.with(|accounts| accounts.token.set_text(text));
        self.settle();
    }

    fn token_text(&self) -> String {
        self.with(|accounts| accounts.token.text().to_string())
    }

    fn connect(&self) {
        self.send(Input::Connect);
    }

    /// The widget, by what it says.
    fn action_row(&self, title: &str) -> adw::ActionRow {
        descendants::<adw::ActionRow>(&self.page())
            .into_iter()
            .find(|row| row.title() == title)
            .unwrap_or_else(|| panic!("no row titled {title:?}"))
    }

    fn button_row(&self, title: &str) -> adw::ButtonRow {
        descendants::<adw::ButtonRow>(&self.page())
            .into_iter()
            .find(|row| row.title() == title)
            .unwrap_or_else(|| panic!("no button titled {title:?}"))
    }

    fn switch(&self) -> adw::SwitchRow {
        descendants::<adw::SwitchRow>(&self.page())
            .into_iter()
            .next()
            .expect("the switch")
    }

    fn sync_now(&self, account: &str) -> gtk::Button {
        descendants::<gtk::Button>(&self.action_row(account))
            .into_iter()
            .find(|button| button.icon_name().as_deref() == Some("view-refresh-symbolic"))
            .expect("Sync Now")
    }

    /// Whether a widget is on screen: it is visible and so are its parents.
    fn shown(widget: &impl IsA<gtk::Widget>) -> bool {
        widget.is_visible() && widget.is_mapped()
    }

    fn description(&self) -> String {
        self.with(|accounts| accounts.shape.description.clone())
    }

    /// Nothing is under way and no question is open.
    fn idle(&self) -> bool {
        self.with(|accounts| matches!(accounts.phase, Phase::Idle))
    }

    fn token_is_red(&self) -> bool {
        self.with(|accounts| accounts.token.has_css_class("error"))
    }

    fn wait_for_notices(&self, count: usize) {
        self.notices.wait_for(count);
        self.settle();
    }

    fn no_pending_question(&self) -> bool {
        self.with(|a| a.pending.is_none())
    }

    fn pending_alert(&self) -> adw::AlertDialog {
        self.with(|a| a.pending.as_ref().map(|p| p.alert.clone()))
            .expect("the question of the saved articles")
    }

    fn asking_alert(&self) -> adw::AlertDialog {
        self.with(|a| match &a.phase {
            Phase::Asking(asked) => Some(asked.alert.clone()),
            _ => None,
        })
        .expect("the question of another account")
    }
}

fn connected(sync: bool, token: Token) -> Status {
    Status {
        account: Account::Connected {
            username: Some("helena.varga@example.org".to_owned()),
            sync,
            last_sync: Some(jiff::Timestamp::now()),
            token,
        },
        ..Status::nothing()
    }
}

/// An account that was disconnected, with `waiting` changes in the queue.
fn kept(waiting: u64) -> Status {
    Status {
        account: Account::Disconnected {
            username: Some("helena.varga@example.org".to_owned()),
            waiting,
        },
        ..Status::nothing()
    }
}

fn plain(text: &str) -> Notice {
    Notice::plain(text)
}

fn ok_connected() -> Connection {
    Connection::Connected { unsynced: None }
}

/// Holds the answer of `connect`, types the token and presses Connect.
fn connecting(rig: &Rig) -> Gate<Connection> {
    let gate = rig.script.on.connect.hold();
    rig.type_token(FAKE);
    rig.connect();
    wait_until("the attempt to reach the core", || gate.arrived() == 1);
    gate
}

// --- The states ----------------------------------------------------------------

/// The space at the left and at the right of the cards, and their width, in a
/// dialog that has all the room it wants, with the text at `percent`.
fn cards_at(percent: i32) -> (f32, f32, f32) {
    start_application();
    let settings = gtk::Settings::default().expect("the settings");
    settings.set_gtk_xft_dpi(96 * 1024 * percent / 100);
    let rig = rig();
    crate::testing::display::resize(&rig.window, 1000, 760);
    crate::testing::display::wait_for_frames(&rig.window, 3);
    rig.settle();
    let page = rig.page();
    assert_eq!(page.width(), 640, "the dialog has its own width");
    let cards: gtk::ListBox =
        crate::testing::widget_inspection::find_descendant_by_type(&page).expect("the cards");
    let bounds = cards.compute_bounds(&page).expect("bounds");
    settings.set_gtk_xft_dpi(96 * 1024);
    (
        bounds.x(),
        640.0 - bounds.x() - bounds.width(),
        bounds.width(),
    )
}

#[gtk::test]
fn the_cards_are_as_wide_as_drawn() {
    assert_eq!(cards_at(100), (32.0, 32.0, 576.0));
}

#[gtk::test]
fn the_cards_stay_inside_the_dialog_when_the_text_is_large() {
    for percent in [125, 150] {
        let (left, right, _) = cards_at(percent);
        assert!(
            left >= 12.0 && right >= 12.0,
            "{percent} %: {left}, {right}"
        );
    }
}

#[gtk::test]
fn disconnected_shows_get_a_token_the_token_and_connect_which_waits_for_the_field() {
    let rig = rig();
    let connect = rig.button_row("Connect");
    assert!(Rig::shown(&rig.action_row("Get a Token")));
    assert!(rig.with(|a| a.token.is_visible()));
    assert!(Rig::shown(&connect));
    assert!(
        !connect.is_sensitive(),
        "insensitive while the field is empty"
    );
    assert!(!Rig::shown(&rig.button_row("Disconnect")));
    assert!(!Rig::shown(&rig.switch()));

    // Only whether there is text is read at each key: spaces are text, and
    // Connect with only spaces asks nothing.
    rig.type_token("   ");
    rig.connect();
    assert_eq!(rig.script.on.connect.times(), 0, "spaces are not a token");
    rig.type_token(FAKE);
    assert!(connect.is_sensitive());
    rig.type_token("");
    assert!(!connect.is_sensitive());
}

#[gtk::test]
fn connect_with_an_empty_field_asks_nothing() {
    let rig = rig();
    rig.connect();
    rig.send(Input::TryAgain);
    assert_eq!(rig.script.on.connect.times(), 0);
}

#[gtk::test]
fn enter_in_the_field_connects() {
    let rig = rig();
    rig.type_token(FAKE);
    rig.with(|a| a.token.emit_by_name::<()>("entry-activated", &[]));
    wait_until("the attempt", || rig.script.on.connect.times() == 1);
}

#[gtk::test]
fn the_button_that_waits_locks_the_field_shows_the_spinner_and_asks_only_once() {
    let rig = rig();
    let gate = connecting(&rig);

    assert_eq!(gate.waiting(), 1);
    let connect = rig.button_row("Connecting…");
    assert!(!connect.is_sensitive());
    assert!(!rig.with(|a| a.token.is_sensitive()));
    assert!(rig.with(|a| a.spinner.is_visible()));
    assert_eq!(
        rig.with(|a| a.spinner.width_request()),
        16,
        "the size of an icon: it has none of its own"
    );
    assert!(!rig.token_is_red());
    assert_eq!(rig.token_text(), FAKE, "the text stays while it waits");

    // Enter, the button and Try Again find it busy.
    rig.connect();
    rig.send(Input::TryAgain);
    assert_eq!(rig.script.on.connect.times(), 1);
    assert_eq!(
        rig.script.on.connect.asked(),
        [Secret::new(FAKE)],
        "the core got the token that was typed"
    );
}

#[gtk::test]
fn a_connection_that_works_empties_the_field_and_shows_the_account() {
    let rig = rig();
    let gate = connecting(&rig);
    // The core says so before it answers.
    rig.will_be(connected(true, Token::Working));

    assert!(gate.answer(ok_connected()));

    wait_until("the account", || Rig::shown(&rig.button_row("Disconnect")));
    assert_eq!(rig.token_text(), "", "the field is emptied");
    assert!(!Rig::shown(&rig.action_row("Get a Token")));
    assert!(Rig::shown(&rig.switch()));
    assert!(rig.switch().is_active());
    assert!(rig
        .action_row("helena.varga@example.org")
        .subtitle()
        .unwrap_or_default()
        .starts_with("Last synced"));
    assert_eq!(rig.notices.all(), [], "the account is the answer");
    assert!(rig.idle());
}

#[gtk::test]
fn the_dialog_that_closes_in_the_middle_stops_the_work_and_forgets_the_token() {
    let rig = rig();
    let gate = connecting(&rig);

    rig.send(Input::DialogClosed);

    wait_until("the core to be told it was dropped", || gate.dropped() == 1);
    assert_eq!(rig.token_text(), "");
    assert!(rig.idle());
    assert!(!gate.answer(ok_connected()), "nobody is left to answer");
    rig.settle();
    assert_eq!(rig.notices.all(), []);
    assert!(
        rig.button_row("Connect").is_visible(),
        "it reads Connect again"
    );
}

#[gtk::test]
fn an_answer_that_was_already_on_its_way_when_the_dialog_closed_is_ignored() {
    let rig = rig();
    let _gate = connecting(&rig);
    // A ticket that is the current one until the dialog closes.
    let late = rig.with(|a| a.attempts.ask());
    rig.send(Input::DialogClosed);

    // The answers that a closed dialog may still receive.
    rig.send(Input::Connected(late, Ok(ok_connected())));
    rig.send(Input::Connected(late, Err(FacadeError::Offline)));
    rig.send(Input::Connected(
        late,
        Ok(Connection::OtherAccount(other_account("fake", "ana", 3, 1))),
    ));

    assert_eq!(rig.notices.all(), [], "no toast for a dialog that is gone");
    assert!(rig.idle(), "no alert for it either");
    assert_eq!(rig.token_text(), "");
    assert!(!rig.token_is_red());
}

#[gtk::test]
fn a_refusal_paints_the_token_red_keeps_the_text_and_typing_clears_it() {
    let rig = rig();
    rig.script.on.connect.fail(FacadeError::InvalidToken);
    rig.type_token(FAKE);
    rig.connect();
    rig.wait_for_notices(1);

    assert_eq!(
        rig.notices.all(),
        [plain(&words::connection(&FacadeError::InvalidToken).0)]
    );
    assert_eq!(
        rig.notices.all()[0].button,
        None,
        "a refusal is not tried again"
    );
    assert!(rig.token_is_red());
    assert_eq!(rig.token_text(), FAKE, "the text is kept for correction");
    assert!(rig.button_row("Connect").is_sensitive());
    assert!(rig.idle());

    rig.type_token(&format!("{FAKE}x"));
    assert!(!rig.token_is_red(), "typing clears the error");
}

#[gtk::test]
fn offline_is_never_red_keeps_the_text_and_offers_try_again_which_asks_again() {
    let rig = rig();
    rig.script.on.connect.fail(FacadeError::Offline);
    rig.type_token(FAKE);
    rig.connect();
    rig.wait_for_notices(1);

    let notice = &rig.notices.all()[0];
    assert_eq!(notice.text, words::connection(&FacadeError::Offline).0);
    assert_eq!(notice.button, Some(Button::TryAgain));
    assert!(notice.stays, "the only trace of what happened");
    assert!(!rig.token_is_red());
    assert_eq!(rig.token_text(), FAKE);

    // Try Again, from the window, with the answer that works.
    rig.script.on.connect.answer(ok_connected());
    rig.will_be(connected(true, Token::Working));
    rig.preferences.send_input(preferences::Input::TryAgain);
    wait_until("the second attempt", || rig.script.on.connect.times() == 2);
    assert_eq!(
        rig.script.on.connect.asked(),
        [Secret::new(FAKE), Secret::new(FAKE)],
        "the same token, read from the field"
    );
    wait_until("the account", || Rig::shown(&rig.button_row("Disconnect")));
}

#[gtk::test]
fn a_server_that_does_not_answer_is_not_red_and_can_be_tried_again() {
    for error in [
        FacadeError::Api(ApiError::Server {
            status: 503,
            retry_after: None,
        }),
        FacadeError::Api(ApiError::Network(RequestFailure::Timeout)),
    ] {
        let rig = rig();
        rig.script.on.connect.fail(error.clone());
        rig.type_token(FAKE);
        rig.connect();
        rig.wait_for_notices(1);

        let notice = &rig.notices.all()[0];
        assert_eq!(notice.text, words::connection(&error).0, "{error:?}");
        assert_eq!(notice.button, Some(Button::TryAgain));
        assert!(!rig.token_is_red());
        assert_eq!(rig.token_text(), FAKE);
    }
}

#[gtk::test]
fn a_keyring_that_is_locked_or_missing_says_so_and_is_not_a_wrong_token() {
    for error in [
        SecretError::Locked,
        SecretError::Denied,
        SecretError::Unavailable,
        SecretError::Failed,
    ] {
        let rig = rig();
        let failure = FacadeError::Secret(error);
        rig.script.on.connect.fail(failure.clone());
        rig.type_token(FAKE);
        rig.connect();
        rig.wait_for_notices(1);

        assert_eq!(rig.notices.all(), [plain(&words::sentence(&failure))]);
        assert!(!rig.token_is_red(), "{error:?}");
        assert_eq!(rig.token_text(), FAKE);
        assert!(rig.button_row("Connect").is_sensitive());
    }
}

#[gtk::test]
fn no_message_the_screen_says_holds_the_token() {
    let rig = rig();
    for error in [
        FacadeError::InvalidToken,
        FacadeError::Offline,
        FacadeError::Secret(SecretError::Locked),
    ] {
        let before = rig.notices.all().len();
        rig.script.on.connect.fail(error);
        rig.type_token(FAKE);
        rig.connect();
        rig.wait_for_notices(before + 1);
    }
    let said = format!("{:?}", rig.notices.all());
    assert!(!said.contains(FAKE), "{said}");
    assert!(!format!("{:?}", rig.script.on.connect.asked()).contains(FAKE));
}

// --- Connected, the switch and Sync Now ------------------------------------------

#[gtk::test]
fn connected_shows_the_account_the_switch_and_disconnect_and_hides_the_token() {
    let rig = rig_with(connected(true, Token::Working));
    assert!(Rig::shown(&rig.button_row("Disconnect")));
    assert!(Rig::shown(&rig.switch()));
    assert!(!Rig::shown(&rig.action_row("Get a Token")));
    assert!(!rig.with(|a| a.token.is_visible()));
    assert!(!Rig::shown(&rig.button_row("Connect")));
    let account = rig.action_row("helena.varga@example.org");
    assert!(account
        .subtitle()
        .unwrap_or_default()
        .starts_with("Last synced"));
    assert!(rig.switch().is_active());
}

#[gtk::test]
fn a_connected_account_that_is_offline_stays_connected_without_an_error() {
    let mut status = connected(true, Token::Working);
    status.network = Network::Offline;
    status.problem = Some(Problem::Offline);
    let rig = rig_with(status);
    assert!(Rig::shown(&rig.button_row("Disconnect")));
    assert!(rig
        .action_row("helena.varga@example.org")
        .subtitle()
        .unwrap_or_default()
        .starts_with("Last synced"));
    assert_eq!(rig.notices.all(), []);
    assert!(!rig.sync_now("helena.varga@example.org").is_sensitive());
}

#[gtk::test]
fn sync_now_is_the_action_of_the_window_whose_owner_says_what_failed() {
    let rig = rig_with(connected(true, Token::Working));
    let asked = std::rc::Rc::new(std::cell::Cell::new(0));
    let action = gtk::gio::SimpleAction::new("sync-now", None);
    action.connect_activate({
        let asked = std::rc::Rc::clone(&asked);
        move |_, _| asked.set(asked.get() + 1)
    });
    gtk::gio::prelude::ActionMapExt::add_action(&rig.window, &action);
    let button = rig.sync_now("helena.varga@example.org");
    assert!(button.is_sensitive());
    assert!(
        button
            .tooltip_markup()
            .is_some_and(|tip| tip.contains("Sync Now")),
        "a tooltip with its name and key"
    );

    button.emit_clicked();
    rig.settle();
    assert_eq!(asked.get(), 1);

    // Insensitive while a cycle runs.
    let mut running = connected(true, Token::Working);
    running.activity = Activity::Receiving { read: 1, total: 9 };
    rig.status(running);
    assert!(!button.is_sensitive());
    rig.send(Input::SyncNow);
    assert_eq!(asked.get(), 1, "no second cycle is asked for");
}

#[gtk::test]
fn the_switch_asks_the_core_waits_for_it_and_a_status_that_changes_is_not_the_person() {
    let rig = rig_with(connected(false, Token::Working));
    let gate = rig.script.on.set_sync.hold();
    let switch = rig.switch();
    assert!(!switch.is_active());

    switch.set_active(true);
    rig.settle();
    wait_until("the question", || gate.arrived() == 1);
    assert_eq!(rig.script.on.set_sync.asked(), [true]);
    assert!(
        switch.is_active() && !switch.is_sensitive(),
        "it shows what was asked and waits"
    );

    rig.will_be(connected(true, Token::Working));
    assert!(gate.answer(None));
    wait_until("the switch to be free", || switch.is_sensitive());
    assert!(switch.is_active());
    assert!(rig.no_pending_question());

    // The core turns it off by itself (an event): the page follows and asks
    // nothing.
    rig.status(connected(false, Token::Working));
    assert!(!switch.is_active());
    rig.settle();
    assert_eq!(rig.script.on.set_sync.times(), 1);
}

#[gtk::test]
fn a_switch_that_fails_goes_back_and_says_why() {
    let rig = rig_with(connected(false, Token::Working));
    rig.script.on.set_sync.fail(FacadeError::NotConnected);
    let switch = rig.switch();
    switch.set_active(true);
    rig.wait_for_notices(1);
    wait_until("the switch to go back", || {
        !switch.is_active() && switch.is_sensitive()
    });
    assert_eq!(
        rig.notices.all(),
        [plain(&words::sentence(&FacadeError::NotConnected))]
    );
}

// --- The question of the saved articles (DEC-068) -------------------------------------

#[gtk::test]
fn turning_the_sync_on_may_ask_what_to_do_with_the_saved_articles() {
    for (response, expected) in [("keep", Some(false)), ("send", Some(true)), ("close", None)] {
        let rig = rig_with(connected(false, Token::Working));
        let question = unsynced(vec![ItemId(4), ItemId(2)]).expect("a question");
        rig.script.on.set_sync.answer(Some(question.clone()));
        rig.switch().set_active(true);
        wait_until("the alert", || !rig.no_pending_question());

        let alert = rig.pending_alert();
        assert_eq!(
            alert.heading().as_deref(),
            Some("Send Saved Articles to Instapaper?")
        );
        assert!(alert.body().contains("2 articles"), "{}", alert.body());
        assert_eq!(alert.response_label("keep"), "Keep in Lectern");
        assert_eq!(alert.response_label("send"), "Send to Instapaper");

        alert.emit_by_name::<()>("response", &[&response]);
        rig.settle();
        match expected {
            Some(send) => {
                wait_until("the answer", || rig.script.on.answer_unsynced.times() == 1);
                assert_eq!(rig.script.on.answer_unsynced.asked(), [(question, send)]);
            }
            None => assert_eq!(
                rig.script.on.answer_unsynced.times(),
                0,
                "closing without an answer marks nothing"
            ),
        }
        assert!(rig.no_pending_question());
    }
}

#[gtk::test]
fn the_question_of_the_saved_articles_also_comes_with_a_connection_and_closes_with_the_dialog() {
    let rig = rig();
    let gate = connecting(&rig);
    rig.will_be(connected(true, Token::Working));
    gate.answer(Connection::Connected {
        unsynced: unsynced(vec![ItemId(1)]),
    });
    wait_until("the alert", || !rig.no_pending_question());
    assert!(rig
        .pending_alert()
        .body()
        .starts_with("1 article that you saved"));
    assert_eq!(rig.token_text(), "");

    rig.send(Input::DialogClosed);
    assert!(rig.no_pending_question());
    assert_eq!(
        rig.script.on.answer_unsynced.times(),
        0,
        "nothing is marked"
    );
}

#[gtk::test]
fn a_failed_answer_to_the_saved_articles_is_told() {
    let rig = rig_with(connected(false, Token::Working));
    rig.script.on.set_sync.answer(unsynced(vec![ItemId(1)]));
    rig.script.on.answer_unsynced.fail(FacadeError::Offline);
    rig.switch().set_active(true);
    wait_until("the alert", || !rig.no_pending_question());
    rig.pending_alert()
        .emit_by_name::<()>("response", &[&"send"]);
    rig.wait_for_notices(1);
    assert_eq!(
        rig.notices.all(),
        [plain(&words::sentence(&FacadeError::Offline))]
    );
}

// --- Another account (DEC-053) -----------------------------------------------------------

/// A token of another account is answered with the question, and the alert is
/// open.
fn other(rig: &Rig) -> Gate<Connection> {
    let gate = rig.script.on.connect.hold();
    rig.type_token("fake-other-account");
    rig.connect();
    wait_until("the attempt", || gate.arrived() == 1);
    gate.answer(Connection::OtherAccount(other_account(
        "fake-other-account",
        "helena.varga@example.org",
        214,
        3,
    )));
    wait_until("the alert", || {
        rig.with(|a| matches!(a.phase, Phase::Asking(_)))
    });
    gate
}

#[gtk::test]
fn another_account_asks_with_the_two_numbers_and_cancel_is_the_default_and_the_close() {
    let rig = rig_with(kept(5));
    other(&rig);
    let alert = rig.asking_alert();

    assert_eq!(
        alert.heading().as_deref(),
        Some("Connect a Different Account?")
    );
    assert_eq!(
        alert.body().as_str(),
        "The 214 articles from helena.varga@example.org will be removed from Lectern. They stay on Instapaper, but 3 changes that were not sent yet will be lost.\n\nWhat is only in Lectern stays, such as articles that were never sent."
    );
    assert_eq!(alert.response_label("cancel"), "Cancel");
    assert_eq!(alert.response_label("replace"), "Remove and Connect");
    assert_eq!(alert.default_response().as_deref(), Some("cancel"));
    assert_eq!(alert.close_response().as_str(), "cancel", "Esc is Cancel");
    assert_eq!(
        alert.response_appearance("replace"),
        adw::ResponseAppearance::Destructive
    );
    // Behind it, the group still reads "Connecting…".
    assert!(rig.button_row("Connecting…").is_visible());
    assert!(rig.with(|a| a.spinner.is_visible()));
    assert_eq!(
        rig.script.on.replace_account.times(),
        0,
        "nothing was asked yet"
    );
}

#[gtk::test]
fn the_alert_opens_with_the_focus_on_cancel() {
    let rig = rig_with(kept(5));
    other(&rig);
    let alert = rig.asking_alert();
    wait_until("the alert to show", || alert.is_mapped());
    crate::testing::display::wait_for_frames(&rig.window, 3);
    rig.settle();
    wait_until("a focus", || {
        adw::prelude::AdwDialogExt::focus(&alert).is_some()
    });
    let focus = adw::prelude::AdwDialogExt::focus(&alert).expect("a focus");
    let button = focus.downcast_ref::<gtk::Button>().expect("a button");
    assert_eq!(button.label().as_deref(), Some("Cancel"));
}

#[gtk::test]
fn cancelling_changes_nothing_empties_the_field_and_asks_nothing() {
    let rig = rig_with(kept(5));
    other(&rig);

    rig.asking_alert()
        .emit_by_name::<()>("response", &[&"cancel"]);
    rig.settle();

    assert!(rig.idle());
    assert_eq!(rig.token_text(), "", "the new token is discarded");
    assert_eq!(rig.script.on.replace_account.times(), 0);
    assert_eq!(rig.notices.all(), []);
    assert!(rig.button_row("Connect").is_visible());
    assert!(!rig.with(|a| a.spinner.is_visible()));
    assert!(rig
        .description()
        .contains("stay in Lectern as local copies"));
}

#[gtk::test]
fn remove_and_connect_replaces_with_the_same_question_and_waits_for_the_answer() {
    let rig = rig_with(kept(5));
    other(&rig);
    let replace = rig.script.on.replace_account.hold();

    rig.asking_alert()
        .emit_by_name::<()>("response", &[&"replace"]);
    wait_until("the replacement", || replace.arrived() == 1);

    assert_eq!(
        rig.script.on.replace_account.asked(),
        [QuestionAsked {
            username: Some("helena.varga@example.org".to_owned()),
            articles: 214,
            changes: 3,
        }]
    );
    assert!(
        rig.button_row("Connecting…").is_visible(),
        "still connecting"
    );
    rig.will_be(connected(true, Token::Working));
    replace.answer(ok_connected());
    wait_until("the account", || Rig::shown(&rig.button_row("Disconnect")));
    assert_eq!(rig.token_text(), "");
}

#[gtk::test]
fn a_replacement_that_finds_the_library_changed_asks_again_with_the_new_numbers() {
    let rig = rig_with(kept(5));
    other(&rig);
    rig.script
        .on
        .replace_account
        .answer(Connection::OtherAccount(other_account(
            "fake-other-account",
            "helena.varga@example.org",
            1,
            0,
        )));

    rig.asking_alert()
        .emit_by_name::<()>("response", &[&"replace"]);
    wait_until("the second alert", || {
        rig.with(|a| matches!(&a.phase, Phase::Asking(_)))
            && rig.asking_alert().body().starts_with("The article from")
    });
    assert_eq!(
        rig.asking_alert().body().as_str(),
        "The article from helena.varga@example.org will be removed from Lectern. It stays on Instapaper.\n\nWhat is only in Lectern stays, such as articles that were never sent."
    );
}

#[gtk::test]
fn a_failed_replacement_keeps_the_token_and_says_why() {
    let rig = rig_with(kept(5));
    other(&rig);
    rig.script.on.replace_account.fail(FacadeError::Offline);

    rig.asking_alert()
        .emit_by_name::<()>("response", &[&"replace"]);
    rig.wait_for_notices(1);

    assert_eq!(rig.notices.all()[0].button, Some(Button::TryAgain));
    assert_eq!(rig.token_text(), "fake-other-account");
    assert!(rig.idle());
}

#[gtk::test]
fn the_dialog_that_closes_with_the_question_open_is_cancel() {
    let rig = rig_with(kept(5));
    other(&rig);
    let alert = rig.asking_alert();

    rig.send(Input::DialogClosed);

    assert!(rig.idle());
    assert_eq!(rig.token_text(), "");
    assert_eq!(
        rig.script.on.replace_account.times(),
        0,
        "nothing was replaced"
    );
    // The late response of the alert that closed is not an answer.
    alert.emit_by_name::<()>("response", &[&"replace"]);
    rig.settle();
    assert_eq!(rig.script.on.replace_account.times(), 0);
}

#[test]
fn the_numbers_of_the_alert_have_their_plural_forms_and_nothing_to_lose_is_not_said() {
    let body = |name: &str, articles, changes| {
        other_account_body(&other_account("fake", name, articles, changes))
    };
    let stays = "\n\nWhat is only in Lectern stays, such as articles that were never sent.";
    assert_eq!(
        body("ana", 214, 1),
        format!("The 214 articles from ana will be removed from Lectern. They stay on Instapaper, but 1 change that was not sent yet will be lost.{stays}")
    );
    assert_eq!(
        body("ana", 214, 0),
        format!("The 214 articles from ana will be removed from Lectern. They stay on Instapaper.{stays}")
    );
    assert_eq!(
        body("ana", 1, 3),
        format!("The article from ana will be removed from Lectern. It stays on Instapaper, but 3 changes that were not sent yet will be lost.{stays}")
    );
    assert_eq!(
        body("ana", 0, 0),
        format!("No articles from ana are in Lectern.{stays}")
    );
    assert_eq!(
        body("ana", 0, 2),
        format!("No articles from ana are in Lectern. 2 changes that were not sent yet will be lost.{stays}")
    );
}

// --- Disconnect ------------------------------------------------------------------------------

fn disconnected_answer(rig: &Rig) -> Disconnected {
    Disconnected {
        undo: rig.script.entry(UndoKind::Disconnect),
        waiting: 2,
    }
}

#[gtk::test]
fn disconnect_acts_at_once_waits_for_its_answer_and_says_it_with_undo() {
    let rig = rig_with(connected(true, Token::Working));
    let gate = rig.script.on.disconnect.hold();
    let button = rig.button_row("Disconnect");

    rig.send(Input::Disconnect);
    wait_until("the command", || gate.arrived() == 1);
    assert!(!button.is_sensitive(), "it cannot be pressed twice");
    rig.send(Input::Disconnect);
    assert_eq!(rig.script.on.disconnect.times(), 1);

    let done = disconnected_answer(&rig);
    rig.will_be(kept(2));
    gate.answer(done);
    rig.wait_for_notices(1);

    assert_eq!(
        rig.notices.all(),
        [Notice::disconnected("Instapaper disconnected", done.undo)]
    );
    assert_eq!(rig.notices.all()[0].button, Some(Button::Undo(done.undo)));
    assert_eq!(rig.notices.all()[0].disconnect, Some(done.undo));
    wait_until("the token rows", || {
        Rig::shown(&rig.action_row("Get a Token"))
    });
    assert!(rig
        .description()
        .contains("stay in Lectern as local copies"));
    assert!(rig.description().ends_with("2 changes wait to be sent."));
}

#[gtk::test]
fn a_disconnect_that_fails_says_so_and_the_account_stays() {
    let rig = rig_with(connected(true, Token::Working));
    rig.script.on.disconnect.fail(FacadeError::Closed);
    rig.send(Input::Disconnect);
    rig.wait_for_notices(1);
    assert_eq!(
        rig.notices.all(),
        [plain(&words::sentence(&FacadeError::Closed))]
    );
    assert!(Rig::shown(&rig.button_row("Disconnect")));
    assert!(
        rig.button_row("Disconnect").is_sensitive(),
        "it can be tried again"
    );
}

#[gtk::test]
fn the_toast_of_a_disconnect_comes_even_if_the_dialog_closed_meanwhile() {
    let rig = rig_with(connected(true, Token::Working));
    let gate = rig.script.on.disconnect.hold();
    rig.send(Input::Disconnect);
    wait_until("the command", || gate.arrived() == 1);

    rig.send(Input::DialogClosed);
    let done = disconnected_answer(&rig);
    gate.answer(done);
    rig.wait_for_notices(1);

    // The window needs it to end the disconnect, and to give Undo.
    assert_eq!(rig.notices.all()[0].disconnect, Some(done.undo));
}

#[gtk::test]
fn a_token_that_stopped_working_shows_the_account_with_a_warning_and_connect_again() {
    let mut status = connected(true, Token::Refused);
    status.waiting = 5;
    let rig = rig_with(status);

    let account = rig.action_row("helena.varga@example.org");
    assert_eq!(
        account.subtitle().as_deref(),
        Some("Instapaper no longer accepts the token")
    );
    let warning = descendants::<gtk::Image>(&account)
        .into_iter()
        .find(|image| image.icon_name().as_deref() == Some("dialog-warning-symbolic"))
        .expect("the warning");
    assert!(warning.is_visible());
    assert_eq!(warning.tooltip_text().as_deref(), Some("Needs a New Token"));
    assert!(!Rig::shown(&rig.switch()));
    assert!(Rig::shown(&rig.action_row("Get a Token")));
    assert!(Rig::shown(&rig.button_row("Disconnect")));
    assert!(!rig.token_is_red(), "nobody refused the new one");
    assert!(rig
        .description()
        .ends_with("Nothing is lost: 5 changes wait to be sent."));

    // A new token connects the same account.
    let again = rig.button_row("Connect Again");
    assert!(!again.is_sensitive());
    rig.script.on.connect.answer(ok_connected());
    rig.type_token(FAKE);
    assert!(again.is_sensitive());
    rig.will_be(connected(true, Token::Working));
    rig.connect();
    wait_until("the token to work", || {
        !Rig::shown(&rig.action_row("Get a Token"))
    });
    assert_eq!(rig.token_text(), "");
}

#[gtk::test]
fn disconnect_gives_up_an_attempt_that_is_running_and_forgets_its_token() {
    let rig = rig_with(connected(true, Token::Refused));
    let gate = rig.script.on.connect.hold();
    rig.type_token(FAKE);
    rig.connect();
    wait_until("the attempt", || gate.arrived() == 1);
    rig.script.on.disconnect.answer(disconnected_answer(&rig));

    rig.send(Input::Disconnect);

    wait_until("the attempt to be dropped", || gate.dropped() == 1);
    assert_eq!(rig.token_text(), "");
    rig.wait_for_notices(1);
}

// --- The secret ----------------------------------------------------------------------------------

#[gtk::test]
fn the_field_empties_when_the_dialog_closes_and_the_eye_closes_with_it() {
    let rig = rig();
    rig.type_token(FAKE);
    let eye = rig
        .with(|a| descendants::<gtk::Button>(&a.token))
        .into_iter()
        .find(|button| {
            button
                .child()
                .and_downcast::<gtk::Image>()
                .is_some_and(|image| image.icon_name().as_deref() == Some("view-reveal-symbolic"))
        })
        .expect("the field has its Show Password button");
    eye.emit_clicked();
    let text = rig
        .with(|a| a.token.delegate().and_downcast::<gtk::Text>())
        .expect("the text");
    assert!(text.property::<bool>("visibility"), "the token is on view");

    rig.preferences.widget().force_close();
    rig.settle();

    assert_eq!(rig.token_text(), "");
    assert!(!text.property::<bool>("visibility"), "bullets again");
    let icon = eye.child().and_downcast::<gtk::Image>().expect("an icon");
    assert_eq!(
        icon.icon_name().as_deref(),
        Some("view-reveal-symbolic"),
        "the eye is closed"
    );
    assert!(!rig.button_row("Connect").is_sensitive());
}

#[gtk::test]
fn reopening_the_dialog_after_a_close_shows_an_empty_field() {
    let rig = rig();
    rig.type_token(FAKE);
    rig.preferences.widget().force_close();
    rig.settle();
    rig.preferences
        .send_input(preferences::Input::Show(preferences::Page::Accounts));
    rig.preferences.widget().present(Some(&rig.window));
    wait_until("the dialog", || rig.preferences.widget().is_mapped());
    assert_eq!(rig.token_text(), "");
}

#[gtk::test]
fn try_again_with_the_dialog_closed_has_no_token_to_send() {
    let rig = rig();
    rig.script.on.connect.fail(FacadeError::Offline);
    rig.type_token(FAKE);
    rig.connect();
    rig.wait_for_notices(1);
    rig.preferences.widget().force_close();
    rig.settle();

    rig.preferences.send_input(preferences::Input::TryAgain);
    rig.settle();

    assert_eq!(
        rig.script.on.connect.times(),
        1,
        "nothing is asked with no token"
    );
}

#[gtk::test]
fn names_that_come_from_outside_are_never_markup() {
    let name = "a&b<i>c</i>@example.org";
    let status = Status {
        account: Account::Connected {
            username: Some(name.to_owned()),
            sync: true,
            last_sync: None,
            token: Token::Working,
        },
        ..Status::nothing()
    };
    let rig = rig_with(status);
    let row = rig.action_row(name);
    assert!(!row.uses_markup());
    assert!(find_label_containing_text(&row, "a&b<i>c</i>@example.org").is_some());

    rig.status(Status {
        account: Account::Disconnected {
            username: Some(name.to_owned()),
            waiting: 0,
        },
        ..Status::nothing()
    });
    assert!(
        find_label_containing_text(&rig.page(), "a&b<i>c</i>@example.org stay in Lectern")
            .is_some(),
        "the description of the group shows the name as it is"
    );
}

// --- The focus ---------------------------------------------------------------------------------------

/// The widget in focus, in the window that holds the dialog.
fn focus_of(rig: &Rig) -> Option<gtk::Widget> {
    let root = rig.page().root()?;
    gtk::prelude::RootExt::focus(&root)
}

/// The focus is on `widget` or inside it.
fn focus_is_in(rig: &Rig, widget: &impl IsA<gtk::Widget>) -> bool {
    focus_of(rig).is_some_and(|focus| {
        &focus == widget.upcast_ref::<gtk::Widget>() || focus.is_ancestor(widget)
    })
}

fn focus_is_on_the_page(rig: &Rig) -> bool {
    focus_of(rig).as_ref() == Some(rig.page().upcast_ref::<gtk::Widget>())
}

#[gtk::test]
fn the_focus_goes_to_the_page_while_the_field_is_locked_and_back_to_the_field_after_a_refusal() {
    let rig = rig();
    let token = rig.with(|a| a.token.clone());
    token.grab_focus();
    let gate = connecting(&rig);
    wait_until("the focus on the page", || focus_is_on_the_page(&rig));

    gate.fail(FacadeError::InvalidToken);
    // What is typed next has a field to reach.
    wait_until("the focus back on the field", || focus_is_in(&rig, &token));
}

#[gtk::test]
fn what_the_core_says_does_not_take_the_focus_from_who_has_it() {
    let rig = rig();
    let row = rig.action_row("Get a Token");
    row.grab_focus();
    rig.status(kept(3));
    assert!(focus_is_in(&rig, &row), "the token is free, and waits");
}

#[gtk::test]
fn esc_while_it_connects_closes_the_dialog_and_gives_the_attempt_up() {
    let rig = rig();
    rig.with(|a| a.token.grab_focus());
    let gate = connecting(&rig);
    wait_until("the focus on the page", || focus_is_on_the_page(&rig));

    press(gtk::gdk::Key::Escape, gtk::gdk::ModifierType::empty());

    wait_until("the dialog to close", || {
        !rig.preferences.widget().is_mapped()
    });
    wait_until("the core to be told", || gate.dropped() == 1);
    assert_eq!(rig.token_text(), "");
}

#[gtk::test]
fn esc_on_each_question_closes_the_question_alone_and_the_keyboard_stays_in_the_preferences() {
    let escape = |rig: &Rig, alert: &adw::AlertDialog| {
        wait_until("the question", || alert.is_mapped());
        crate::testing::display::wait_for_frames(&rig.window, 3);
        press(gtk::gdk::Key::Escape, gtk::gdk::ModifierType::empty());
        wait_until("the question to close", || !alert.is_mapped());
        rig.preferences.process_events();
        assert!(rig.preferences.widget().is_mapped(), "the Preferences stay");
    };

    let rig = rig_with(kept(5));
    rig.with(|a| a.token.grab_focus());
    other(&rig);
    escape(&rig, &rig.asking_alert());
    assert_eq!(rig.script.on.replace_account.times(), 0, "Esc is Cancel");
    let token = rig.with(|a| a.token.clone());
    wait_until("the keyboard in the field", || focus_is_in(&rig, &token));
    drop(rig);

    let rig = rig_with(connected(false, Token::Working));
    rig.script.on.set_sync.answer(unsynced(vec![ItemId(1)]));
    rig.switch().grab_focus();
    press(gtk::gdk::Key::Return, gtk::gdk::ModifierType::empty());
    wait_until("the alert", || !rig.no_pending_question());
    escape(&rig, &rig.pending_alert());
    assert_eq!(rig.script.on.answer_unsynced.times(), 0, "no answer");
    // The switch was locked while it asked: the page has had the keyboard since.
    wait_until("the keyboard on the page", || focus_is_on_the_page(&rig));
}

#[gtk::test]
fn the_focus_stays_in_the_dialog_after_a_connection_and_after_disconnect() {
    let rig = rig();
    rig.with(|a| a.token.grab_focus());
    let gate = connecting(&rig);
    rig.will_be(connected(true, Token::Working));
    gate.answer(ok_connected());
    wait_until("the account", || Rig::shown(&rig.button_row("Disconnect")));
    // The token's row went away with the focus on it: the page has it.
    wait_until("the focus on the page", || focus_is_on_the_page(&rig));

    rig.button_row("Disconnect").grab_focus();
    rig.script.on.disconnect.answer(disconnected_answer(&rig));
    rig.will_be(kept(2));
    rig.send(Input::Disconnect);
    let token = rig.with(|a| a.token.clone());
    wait_until("the token to be free again", || {
        Rig::shown(&token) && focus_is_in(&rig, &token)
    });
}

#[gtk::test]
fn the_switch_and_sync_now_wait_while_disconnect_waits_and_the_undo_is_not_lost() {
    let rig = rig_with(connected(true, Token::Working));
    let gate = rig.script.on.disconnect.hold();
    rig.send(Input::Disconnect);
    wait_until("the command", || gate.arrived() == 1);

    assert!(!rig.switch().is_sensitive());
    assert!(!rig.sync_now("helena.varga@example.org").is_sensitive());
    rig.send(Input::SyncNow);
    assert_eq!(rig.script.on.sync_now.times(), 0, "no cycle is asked for");

    let done = disconnected_answer(&rig);
    rig.will_be(kept(2));
    gate.answer(done);
    rig.wait_for_notices(1);
    assert_eq!(
        rig.notices.all(),
        [Notice::disconnected("Instapaper disconnected", done.undo)],
        "the Undo is the only thing said"
    );
}

// --- A connection that begins ---------------------------------------------------------------------------

/// How many times the dialog said that a connection began, since the last
/// time this was asked.
fn connections_begun(rig: &Rig) -> usize {
    rig.preferences.process_events();
    let mut begun = 0;
    while let Some(output) = rig.preferences.try_recv_output() {
        if matches!(output, preferences::Output::Connecting) {
            begun += 1;
        }
    }
    begun
}

#[gtk::test]
fn a_connection_that_begins_says_so_by_the_button_by_enter_and_by_try_again() {
    let rig = rig();
    connections_begun(&rig);
    // Nothing to connect with, nothing begins.
    rig.connect();
    assert_eq!(connections_begun(&rig), 0);

    rig.script.on.connect.fail(FacadeError::Offline);
    rig.type_token(FAKE);
    rig.connect();
    rig.wait_for_notices(1);
    assert_eq!(connections_begun(&rig), 1, "the button");

    wait_until("it to be idle", || rig.idle());
    rig.with(|a| a.token.emit_by_name::<()>("entry-activated", &[]));
    wait_until("the second attempt", || rig.script.on.connect.times() == 2);
    wait_until("it to be idle", || rig.idle());
    assert_eq!(connections_begun(&rig), 1, "Enter");

    rig.preferences.send_input(preferences::Input::TryAgain);
    wait_until("the third attempt", || rig.script.on.connect.times() == 3);
    wait_until("it to be idle", || rig.idle());
    assert_eq!(connections_begun(&rig), 1, "Try Again");

    // One that is under way is not begun twice.
    let gate = rig.script.on.connect.hold();
    rig.connect();
    wait_until("the attempt", || gate.arrived() == 1);
    connections_begun(&rig);
    rig.connect();
    rig.send(Input::TryAgain);
    assert_eq!(connections_begun(&rig), 0);
}

#[gtk::test]
fn connect_waits_for_more_than_spaces() {
    let rig = rig();
    for (text, ready) in [
        ("   ", false),
        (" \u{a0}\t", false),
        (FAKE, true),
        ("  fake", true),
        ("", false),
    ] {
        rig.type_token(text);
        assert_eq!(rig.button_row("Connect").is_sensitive(), ready, "{text:?}");
    }
    rig.type_token("   ");
    rig.connect();
    assert_eq!(rig.script.on.connect.times(), 0);
}

// --- What the row says --------------------------------------------------------------------------------------

#[gtk::test]
fn a_problem_that_lasts_is_said_in_the_account_row_and_offline_is_not() {
    let mut status = connected(true, Token::Working);
    status.problem = Some(Problem::Suspended);
    let rig = rig_with(status);
    assert_eq!(
        rig.action_row("helena.varga@example.org")
            .subtitle()
            .as_deref(),
        words::problem(&Problem::Suspended).as_deref()
    );
    assert_eq!(rig.notices.all(), [], "the row says it, no toast does");

    let mut offline = connected(true, Token::Working);
    offline.network = Network::Offline;
    offline.problem = Some(Problem::Offline);
    rig.status(offline);
    assert!(rig
        .action_row("helena.varga@example.org")
        .subtitle()
        .unwrap_or_default()
        .starts_with("Last synced"));
}

fn minutes_ago(seconds: i64) -> Option<jiff::Timestamp> {
    let now = jiff::Timestamp::now().as_second();
    jiff::Timestamp::from_second(now - seconds).ok()
}

#[gtk::test]
fn the_time_on_the_row_moves_while_the_dialog_is_open_and_the_clock_stops_with_it() {
    let mut status = connected(true, Token::Working);
    if let Account::Connected { last_sync, .. } = &mut status.account {
        *last_sync = minutes_ago(0);
    }
    let rig = rig_with(status);
    let subtitle = || {
        rig.action_row("helena.varga@example.org")
            .subtitle()
            .unwrap_or_default()
            .to_string()
    };
    assert_eq!(subtitle(), "Last synced just now");
    assert!(rig.with(|a| a.wake.due_in()).is_some(), "a clock is armed");

    // The minute turns, and the page is woken for it.
    crate::status::wake::sleep(jiff::SignedDuration::from_secs(61));
    rig.send(Input::Wake(0));
    assert_eq!(subtitle(), "Last synced 1 minute ago");

    rig.preferences.widget().force_close();
    wait_until("the clock to stop", || {
        rig.with(|a| a.wake.due_in()).is_none()
    });
}

#[gtk::test]
fn a_day_is_a_day_from_the_first_to_the_second_as_the_bar_says() {
    let mut status = connected(true, Token::Working);
    if let Account::Connected { last_sync, .. } = &mut status.account {
        *last_sync = minutes_ago(30 * 3_600);
    }
    let rig = rig_with(status);
    assert_eq!(
        rig.action_row("helena.varga@example.org")
            .subtitle()
            .as_deref(),
        Some("Last synced 1 day ago")
    );
}

#[gtk::test]
fn the_state_is_read_again_when_the_dialog_opens() {
    let rig = rig();
    rig.preferences.widget().force_close();
    rig.settle();
    // It changed while the dialog was closed, and no event told this page.
    rig.will_be(connected(true, Token::Working));

    rig.preferences
        .send_input(preferences::Input::Show(preferences::Page::Accounts));
    rig.preferences.widget().present(Some(&rig.window));
    wait_until("the account", || Rig::shown(&rig.button_row("Disconnect")));
}

#[gtk::test]
fn a_refused_token_is_invalid_to_a_screen_reader_until_it_is_touched() {
    let rig = rig();
    let token = rig.with(|a| a.token.clone());
    let invalid = |token: &adw::PasswordEntryRow| {
        gtk::test_accessible_has_state(
            token.upcast_ref::<gtk::Widget>(),
            gtk::AccessibleState::Invalid,
        )
    };
    assert!(!invalid(&token));
    rig.script.on.connect.fail(FacadeError::InvalidToken);
    rig.type_token(FAKE);
    rig.connect();
    rig.wait_for_notices(1);
    assert!(invalid(&token), "refused");
    rig.type_token(&format!("{FAKE}x"));
    assert!(!invalid(&token), "typing clears it");
}

// --- Get a Token ------------------------------------------------------------------------------------------------

#[gtk::test]
fn get_a_token_opens_instapapers_page_and_a_browser_that_did_not_open_is_told() {
    assert_eq!(
        GET_TOKEN,
        "https://www.instapaper.com/developers/applications"
    );
    let rig = rig();
    assert!(rig.action_row("Get a Token").is_activatable());

    rig.send(Input::Launched(true));
    assert_eq!(rig.notices.all(), [], "it opened");
    rig.send(Input::Launched(false));
    rig.wait_for_notices(1);
    assert_eq!(
        rig.notices.all(),
        [plain("Lectern could not open the browser.")]
    );
}

// --- The question of the saved articles, once more ----------------------------------------------------------------

#[gtk::test]
fn the_question_of_the_saved_articles_says_it_is_for_good_and_keeping_is_what_enter_does() {
    let rig = rig_with(connected(false, Token::Working));
    let question = unsynced(vec![ItemId(4), ItemId(2)]).expect("a question");
    rig.script.on.set_sync.answer(Some(question.clone()));
    rig.switch().set_active(true);
    wait_until("the alert", || !rig.no_pending_question());
    let alert = rig.pending_alert();

    assert!(
        alert
            .body()
            .ends_with(" Lectern does not ask about these articles again."),
        "{}",
        alert.body()
    );
    assert_eq!(alert.default_response().as_deref(), Some("keep"));
    assert_eq!(alert.close_response().as_str(), "close");

    // The first focus is on what sends nothing, so that Enter keeps.
    wait_until("the alert to show", || alert.is_mapped());
    crate::testing::display::wait_for_frames(&rig.window, 3);
    wait_until("a focus", || {
        adw::prelude::AdwDialogExt::focus(&alert).is_some()
    });
    let focus = adw::prelude::AdwDialogExt::focus(&alert).expect("a focus");
    assert_eq!(
        focus
            .downcast_ref::<gtk::Button>()
            .and_then(gtk::Button::label)
            .as_deref(),
        Some("Keep in Lectern")
    );

    press(gtk::gdk::Key::Return, gtk::gdk::ModifierType::empty());
    wait_until("the answer", || rig.script.on.answer_unsynced.times() == 1);
    assert_eq!(rig.script.on.answer_unsynced.asked(), [(question, false)]);
}

#[gtk::test]
fn closing_the_question_of_the_saved_articles_marks_nothing() {
    let rig = rig_with(connected(false, Token::Working));
    rig.script
        .on
        .set_sync
        .answer(unsynced(vec![ItemId(4), ItemId(2)]));
    rig.switch().set_active(true);
    wait_until("the alert", || !rig.no_pending_question());
    let alert = rig.pending_alert();
    wait_until("the alert to show", || alert.is_mapped());

    alert.close();
    wait_until("the question to be over", || rig.no_pending_question());
    rig.settle();
    assert_eq!(rig.script.on.answer_unsynced.times(), 0);
}

#[gtk::test]
fn the_question_of_the_saved_articles_waits_for_the_page_if_the_dialog_closed_meanwhile() {
    let rig = rig_with(connected(false, Token::Working));
    let gate = rig.script.on.set_sync.hold();
    rig.switch().set_active(true);
    wait_until("the question", || gate.arrived() == 1);
    rig.preferences.widget().force_close();
    wait_until("the page to leave", || !rig.page().is_mapped());

    rig.will_be(connected(true, Token::Working));
    gate.answer(unsynced(vec![ItemId(1)]));
    wait_until("the answer", || rig.with(|a| a.deferred.is_some()));
    assert!(rig.no_pending_question(), "no window of its own");

    // It is asked when the dialog opens again.
    rig.preferences
        .send_input(preferences::Input::Show(preferences::Page::Accounts));
    rig.preferences.widget().present(Some(&rig.window));
    wait_until("the question", || !rig.no_pending_question());
    assert!(rig.with(|a| a.deferred.is_none()));
}

#[gtk::test]
fn the_question_of_the_saved_articles_is_dropped_when_the_person_disconnects_before_it_comes() {
    for closed in [false, true] {
        let rig = rig_with(connected(false, Token::Working));
        let turn = rig.script.on.set_sync.hold();
        let leave = rig.script.on.disconnect.hold();
        rig.switch().set_active(true);
        wait_until("the switch", || turn.arrived() == 1);
        rig.send(Input::Disconnect);
        wait_until("the disconnect", || leave.arrived() == 1);
        if closed {
            rig.preferences.widget().force_close();
            wait_until("the page to leave", || !rig.page().is_mapped());
        }

        rig.will_be(connected(true, Token::Working));
        turn.answer(unsynced(vec![ItemId(1)]));
        wait_until("the answer", || rig.with(|a| a.switching.is_none()));
        assert!(rig.no_pending_question(), "there is nowhere to send them");
        assert!(rig.with(|a| a.deferred.is_none()), "nor later");
    }
}

// --- The dialog ---------------------------------------------------------------------------------------

#[gtk::test]
fn the_dialog_opens_at_accounts_and_the_actions_that_connect_present_it() {
    let rig = rig();
    assert_eq!(
        rig.preferences.widget().visible_page_name().as_deref(),
        Some("accounts")
    );
    // What was said while it opened.
    while rig.preferences.try_recv_output().is_some() {}
    for id in [
        Id::ConnectInstapaper,
        Id::ConnectInstapaperAgain,
        Id::Preferences,
    ] {
        rig.preferences.send_input(preferences::Input::Action(id));
        rig.preferences.process_events();
        assert!(matches!(
            rig.preferences.try_recv_output(),
            Some(preferences::Output::Present)
        ));
    }
}
