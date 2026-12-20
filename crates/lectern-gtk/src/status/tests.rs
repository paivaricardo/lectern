// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The status of the sync, one rule per test: the six rows of the table and
//! the two that the table leaves out, what each control does, the calm of the
//! spinner, the time that stays true and the timer that is armed for it and
//! for nothing else. The pure rules (the damper, the words, the time) have
//! their tests in their own files.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use jiff::{SignedDuration, Timestamp};
use lectern_core::facade::state::{
    Account, Activity, Network, Problem, Standing, Status as CoreStatus, Token,
};
use lectern_core::facade::{Event, FacadeError};
use lectern_core::secrets::SecretError;
use relm4::gtk::gio::prelude::ActionGroupExt;
use relm4::{gtk, ComponentController};

use super::*;
use crate::contract::Notice;
use crate::core::words as core_words;
use crate::status::announce;
use crate::testing::display::{start_application, wait_until};
use crate::testing::fixture::{Fixture, Notices};
use crate::testing::scripted::Script;
use crate::testing::widget_inspection::find_all_descendants_by_type;
use crate::testing::ComponentTester;

// --- A bar in a window with the actions of the catalog -----------------------

struct Harness {
    tester: ComponentTester<Status>,
    window: gtk::ApplicationWindow,
    script: Arc<Script>,
    notices: Notices,
    /// Every action the window was asked for, in order.
    fired: Rc<RefCell<Vec<Id>>>,
}

impl Drop for Harness {
    fn drop(&mut self) {
        self.window.destroy();
    }
}

fn ago(seconds: i64) -> Timestamp {
    wake::wall() - SignedDuration::from_secs(seconds)
}

/// A connected account, syncing, with a token that works, that last synced
/// `last` seconds ago.
fn connected(last: Option<i64>) -> CoreStatus {
    CoreStatus {
        account: Account::Connected {
            username: None,
            sync: true,
            last_sync: last.map(ago),
            token: Token::Working,
        },
        activity: Activity::Idle,
        network: Network::Online,
        waiting: 0,
        problem: None,
    }
}

fn running(mut status: CoreStatus) -> CoreStatus {
    status.activity = Activity::Receiving { read: 3, total: 10 };
    status
}

fn offline(mut status: CoreStatus) -> CoreStatus {
    status.network = Network::Offline;
    status
}

fn token_stopped(waiting: u64) -> CoreStatus {
    let mut status = connected(Some(300));
    if let Account::Connected { token, .. } = &mut status.account {
        *token = Token::Refused;
    }
    status.waiting = waiting;
    status
}

fn sync_off() -> CoreStatus {
    let mut status = connected(Some(300));
    if let Account::Connected { sync, .. } = &mut status.account {
        *sync = false;
    }
    status
}

fn keyring_locked() -> CoreStatus {
    let mut status = connected(Some(300));
    if let Account::Connected { token, .. } = &mut status.account {
        *token = Token::Unreadable(SecretError::Locked);
    }
    status
}

/// The bar, opened on a core whose status is `first`, in a window, on screen.
fn open_with(first: Option<CoreStatus>) -> Harness {
    start_application();
    let fixture = Fixture::new();
    let (core, script) = fixture.scripted();
    if let Some(first) = first {
        *script.status.lock().expect("a lock") = Some(first);
    }
    let (toasts, notices) = Notices::collect();
    let tester = ComponentTester::<Status>::launch_keeping(
        Init {
            services: Services { core, toasts },
        },
        fixture,
    );

    let window = gtk::ApplicationWindow::new(&crate::testing::display::start_application());
    let fired = Rc::new(RefCell::new(Vec::new()));
    let (record, input) = (Rc::clone(&fired), tester.controller().sender().clone());
    catalog::install_window_actions(&window, move |id| {
        record.borrow_mut().push(id);
        // The window sends Sync Now to the status through the sections.
        if id == Id::SyncNow {
            let _ = input.send(Input::Action(id));
        }
    });
    window.set_child(Some(tester.widget()));
    window.present();
    let bar = tester.widget().clone();
    wait_until("the bar to be on screen", || bar.is_mapped());
    wait_until("the bar to know it", || tester.model().mapped);
    Harness {
        tester,
        window,
        script,
        notices,
        fired,
    }
}

fn open(first: CoreStatus) -> Harness {
    open_with(Some(first))
}

impl Harness {
    fn say(&self, status: CoreStatus) {
        *self.script.status.lock().expect("a lock") = Some(status.clone());
        self.tester.send_input(Input::Core(Event::Status(status)));
        self.tester.process_events();
    }

    fn labels(&self) -> (String, Option<String>) {
        let labels = find_all_descendants_by_type::<gtk::Label>(self.tester.widget());
        let (first, second) = (&labels[0], &labels[1]);
        (
            first.label().to_string(),
            second.is_visible().then(|| second.label().to_string()),
        )
    }

    fn first(&self) -> String {
        self.labels().0
    }

    fn button(&self, id: Id) -> gtk::Button {
        find_all_descendants_by_type::<gtk::Button>(self.tester.widget())
            .into_iter()
            .find(|button| match id {
                // Sync Now is the button of the bar, not the window's action.
                Id::SyncNow => button.has_css_class("status-sync-now"),
                _ => button.action_name().as_deref() == Some(&id.detailed_name()),
            })
            .expect("the button")
    }

    fn spinner(&self) -> adw::Spinner {
        find_all_descendants_by_type::<adw::Spinner>(self.tester.widget())
            .into_iter()
            .next()
            .expect("the spinner")
    }

    /// Which control is on screen.
    fn control(&self) -> &'static str {
        let button = self.button(Id::SyncNow).is_visible();
        let again = self.button(Id::ConnectInstapaperAgain).is_visible();
        let spinner = self.spinner().is_visible();
        match (button, spinner, again) {
            (false, false, false) => "none",
            (true, false, false) => "sync",
            // The spinner turns inside the button.
            (true, true, false) => "spinner",
            (false, false, true) => "again",
            other => panic!("more than one control: {other:?}"),
        }
    }

    /// Whether the window's own action is on offer.
    fn action_enabled(&self) -> bool {
        self.window.is_action_enabled("sync-now")
    }
}

fn pause(wait: Duration) {
    crate::testing::display::run_for(wait);
}

// --- The rows of the table ---------------------------------------------------

#[gtk::test]
fn in_sync_says_synced_and_when_and_offers_sync_now() {
    let bar = open(connected(Some(120)));

    assert_eq!(
        bar.labels(),
        (
            "Synced with Instapaper".into(),
            Some("2 minutes ago".into())
        )
    );
    assert_eq!(bar.control(), "sync");
    assert!(bar.button(Id::SyncNow).is_sensitive());
    assert!(bar.action_enabled());
}

#[gtk::test]
fn offline_keeps_the_two_lines_and_the_button_is_insensitive_in_the_window_too() {
    let bar = open(offline(connected(Some(120))));

    assert_eq!(
        bar.labels(),
        (
            "Synced with Instapaper".into(),
            Some("2 minutes ago".into())
        )
    );
    assert_eq!(bar.control(), "sync");
    assert!(!bar.button(Id::SyncNow).is_sensitive());
    // So Ctrl+R and the item of Main Menu do nothing either.
    assert!(!bar.action_enabled());
}

#[gtk::test]
fn the_token_that_stopped_says_how_many_changes_wait_and_its_button_opens_the_accounts() {
    let bar = open(token_stopped(5));

    assert_eq!(
        bar.labels(),
        (
            "Instapaper needs a new token".into(),
            Some("5 changes wait to be sent".into())
        )
    );
    assert_eq!(bar.control(), "again");

    bar.button(Id::ConnectInstapaperAgain).emit_clicked();
    bar.tester.process_events();
    assert_eq!(*bar.fired.borrow(), [Id::ConnectInstapaperAgain]);
    // And it is the only notice: no toast.
    assert_eq!(bar.notices.all(), []);
}

#[gtk::test]
fn with_the_switch_off_or_no_account_there_is_no_button_and_a_line_about_to_read() {
    for (status, first) in [
        (sync_off(), "Not syncing with Instapaper"),
        (CoreStatus::nothing(), "Not connected to Instapaper"),
    ] {
        let bar = open(status);
        assert_eq!(
            bar.labels(),
            (first.into(), Some("To Read stays in Lectern".into()))
        );
        assert_eq!(bar.control(), "none");
        assert!(!bar.action_enabled());
    }
}

#[gtk::test]
fn an_account_that_never_synced_does_not_say_synced() {
    let bar = open(connected(None));

    assert_eq!(
        bar.labels(),
        ("Not synced with Instapaper yet".into(), None)
    );
    assert_eq!(bar.control(), "sync");
    assert!(bar.action_enabled());
}

#[gtk::test]
fn a_keyring_that_cannot_be_read_says_so_and_sync_now_still_tries_it() {
    let bar = open(keyring_locked());

    assert_eq!(
        bar.labels(),
        (
            "The keyring is locked".into(),
            Some("Syncing waits for the keyring".into())
        )
    );
    assert_eq!(bar.control(), "sync");
    assert!(bar.action_enabled(), "Sync Now reads the keyring again");
}

#[gtk::test]
fn a_problem_that_has_no_row_leaves_the_bar_as_it_was() {
    for problem in [
        Problem::Suspended,
        Problem::ParseQuota,
        Problem::ServerFailing,
        Problem::Internal,
        Problem::RateLimited { until: None },
    ] {
        let mut status = connected(Some(120));
        status.problem = Some(problem);
        let bar = open(status);
        assert_eq!(bar.first(), "Synced with Instapaper");
        assert_eq!(bar.control(), "sync");
    }
}

#[gtk::test]
fn a_bar_that_opens_late_reads_the_status_and_does_not_wait_for_an_event() {
    // The cycle began long before the bar existed; no event is coming.
    let bar = open(token_stopped(1));
    assert_eq!(bar.labels().1.as_deref(), Some("1 change waits to be sent"));
    assert_eq!(bar.control(), "again");

    let bar = open_with(None);
    assert_eq!(bar.first(), "Not connected to Instapaper");
}

#[gtk::test]
fn a_reload_reads_the_status_again_since_events_may_have_been_missed() {
    let bar = open(connected(Some(120)));
    // The core changed while the bar was not reading: no `Status` event came.
    *bar.script.status.lock().expect("a lock") = Some(token_stopped(2));

    bar.tester.send_input(Input::Core(Event::Reload));
    bar.tester.process_events();

    assert_eq!(bar.first(), "Instapaper needs a new token");
    assert_eq!(bar.control(), "again");
}

#[gtk::test]
fn the_events_that_are_not_about_the_sync_change_nothing() {
    let bar = open(connected(Some(120)));
    for event in [
        Event::Folders,
        Event::Tags,
        Event::Settings,
        Event::Articles(lectern_core::facade::events::Articles::Unknown),
    ] {
        bar.tester.send_input(Input::Core(event));
    }
    bar.tester.process_events();
    assert_eq!(bar.first(), "Synced with Instapaper");
    assert!(bar.tester.model().wake.due_in().is_some());
}

// --- Sync Now ------------------------------------------------------------------

#[gtk::test]
fn sync_now_asks_the_core_once_by_the_button() {
    let bar = open(connected(Some(120)));

    bar.button(Id::SyncNow).emit_clicked();
    wait_until("the core to be asked", || {
        bar.script.on.sync_now.times() == 1
    });

    assert_eq!(bar.notices.all(), [], "the bar shows it working, no toast");
}

#[gtk::test]
fn sync_now_cannot_be_done_where_the_core_would_refuse_it() {
    for status in [
        offline(connected(Some(120))),
        offline(keyring_locked()),
        offline(token_stopped(2)),
        sync_off(),
        CoreStatus::nothing(),
    ] {
        let bar = open(status);
        // The action is off, so the key and the item of Main Menu do nothing,
        // and the button is not there or cannot be pressed.
        assert!(!bar.action_enabled());
        assert!(!bar.button(Id::SyncNow).is_sensitive() || !bar.button(Id::SyncNow).is_visible());
        assert_eq!(bar.script.on.sync_now.times(), 0);
    }
}

#[gtk::test]
fn a_sync_now_that_the_core_refuses_is_a_toast_in_the_words_of_the_core() {
    let bar = open(connected(Some(120)));
    bar.script.on.sync_now.fail(FacadeError::Offline);

    bar.button(Id::SyncNow).emit_clicked();
    bar.notices.wait_for(1);

    assert_eq!(
        bar.notices.all(),
        [Notice::plain(core_words::sentence(&FacadeError::Offline))]
    );
}

#[gtk::test]
fn the_action_follows_the_standing_as_it_changes_and_not_the_calm_of_the_bar() {
    let bar = open(connected(Some(120)));
    assert!(bar.action_enabled());

    bar.say(offline(connected(Some(120))));
    // At once: a key that the core would refuse is not left on for a moment.
    assert!(!bar.action_enabled());
    assert!(!bar.button(Id::SyncNow).is_sensitive());

    bar.say(connected(Some(120)));
    assert!(bar.action_enabled(), "the key is back at once");
    // The bar still says "offline" for the time that the banner takes to go,
    // and offers nothing in the meantime.
    assert!(!bar.button(Id::SyncNow).is_sensitive());
    wait_until("the bar to say it is back", || {
        bar.button(Id::SyncNow).is_sensitive()
    });

    bar.say(token_stopped(1));
    assert!(bar.action_enabled(), "it opens the accounts, see below");

    bar.say(offline(token_stopped(1)));
    assert!(!bar.action_enabled(), "offline it is off, whatever else");
}

// --- Calm ------------------------------------------------------------------------

#[gtk::test]
fn a_cycle_that_begins_and_ends_in_an_instant_never_draws_its_spinner() {
    let bar = open(connected(Some(120)));

    for _ in 0..3 {
        bar.say(running(connected(Some(120))));
        assert_eq!(bar.control(), "sync", "the spinner waits");
        assert_eq!(bar.first(), "Synced with Instapaper");
        bar.say(connected(Some(0)));
    }
    // And long after, with every timer that could have come.
    pause(SPINNER_AFTER + Duration::from_millis(200));
    assert_eq!(bar.control(), "sync");
    assert_eq!(
        bar.labels(),
        ("Synced with Instapaper".into(), Some("Just now".into()))
    );
}

#[gtk::test]
fn a_cycle_that_lasts_shows_the_spinner_and_the_last_sync_and_then_leaves_it_long_enough() {
    let bar = open(connected(Some(1_800)));
    bar.say(running(connected(Some(1_800))));
    assert_eq!(bar.control(), "sync");

    wait_until("the spinner", || bar.control() == "spinner");
    let came = std::time::Instant::now();
    assert_eq!(
        bar.labels(),
        (
            "Syncing with Instapaper…".into(),
            Some("Last synced 30 minutes ago".into())
        )
    );
    assert!(
        bar.button(Id::SyncNow).is_visible(),
        "the spinner turns in the button, which stays"
    );

    // The cycle ends at once; the spinner has been seen for 0 ms.
    bar.say(connected(Some(0)));
    assert_eq!(bar.control(), "spinner", "held");
    wait_until("the spinner to leave", || bar.control() == "sync");
    assert!(came.elapsed() >= SPINNER_STAYS.saturating_sub(Duration::from_millis(20)));
    assert_eq!(bar.labels().1.as_deref(), Some("Just now"));
}

#[gtk::test]
fn a_click_on_sync_now_shows_the_spinner_without_the_delay() {
    let bar = open(connected(Some(120)));
    bar.button(Id::SyncNow).emit_clicked();
    bar.tester.process_events();

    bar.say(running(connected(Some(120))));

    assert_eq!(bar.control(), "spinner");
    bar.say(connected(Some(0)));
    assert_eq!(bar.control(), "spinner", "and it is seen to end");
    wait_until("the end of it", || bar.control() == "sync");
}

#[gtk::test]
fn a_token_that_stops_while_the_spinner_turns_is_not_made_to_wait_for_it() {
    let bar = open(connected(Some(120)));
    bar.say(running(connected(Some(120))));
    wait_until("the spinner", || bar.control() == "spinner");

    bar.say(token_stopped(3));

    assert_eq!(bar.control(), "again");
    assert_eq!(bar.first(), "Instapaper needs a new token");
}

#[gtk::test]
fn long_sequences_of_events_in_odd_orders_end_as_the_core_says() {
    let bar = open(connected(Some(120)));
    let states = [
        connected(Some(120)),
        running(connected(Some(120))),
        offline(connected(Some(120))),
        running(connected(Some(60))),
        token_stopped(4),
        connected(None),
        sync_off(),
        keyring_locked(),
        CoreStatus::nothing(),
        running(connected(None)),
    ];
    let mut seed = 99_u64;
    let mut last = 0;
    for _ in 0..400 {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        last = usize::try_from(seed >> 33).expect("small") % states.len();
        // Said twice, as the core does when two parts change together.
        bar.say(states[last].clone());
        bar.say(states[last].clone());
        if seed.is_multiple_of(7) {
            pause(Duration::from_millis(2));
        }
    }
    // One of the same kind of thing at the end, so that the bar must settle.
    bar.say(states[2].clone());
    let truth = states[2].standing();
    wait_until("the bar to settle on the truth", || {
        bar.tester.model().damper.shown() == &truth
    });
    assert_eq!(bar.control(), "sync");
    assert!(!bar.action_enabled());
    assert_eq!(bar.script.on.sync_now.times(), 0, "events ask for nothing");
    let _ = last;
}

#[test]
fn a_screen_reader_is_told_of_the_token_once_and_of_nothing_else() {
    let now = Timestamp::now();
    let in_sync = Standing::InSync { last_sync: now };
    let syncing = Standing::Syncing {
        last_sync: Some(now),
    };
    let stopped = Standing::TokenStopped { waiting: 2 };
    let more = Standing::TokenStopped { waiting: 3 };
    let told = Some("Instapaper needs a new token".to_owned());

    assert_eq!(announcement(&in_sync, &stopped), told);
    assert_eq!(announcement(&syncing, &stopped), told);
    // Again and again with more changes waiting: nothing more.
    assert_eq!(announcement(&stopped, &stopped), None);
    assert_eq!(announcement(&stopped, &more), None);
    // No other step is told: not the cycle, not the offline, not the sync that
    // ended, not the token that comes back.
    let quiet = [
        in_sync.clone(),
        syncing,
        Standing::Offline {
            last_sync: Some(now),
        },
        Standing::NeverSynced,
        Standing::NotSyncing,
        Standing::NoAccount,
    ];
    for from in &quiet {
        for to in &quiet {
            assert_eq!(announcement(from, to), None, "{from:?} to {to:?}");
        }
        assert_eq!(announcement(&stopped, from), None);
    }
}

// --- Time ----------------------------------------------------------------------------

#[gtk::test]
fn the_last_sync_keeps_true_with_no_event_and_the_timer_is_for_that_moment_only() {
    // 58 seconds ago: "Just now" for two seconds more. The time of day waits
    // for the test: the two seconds that the window takes to open on a slow
    // machine are not the two that the age has left.
    wake::hold_the_clock();
    let bar = open(connected(Some(58)));
    assert_eq!(bar.labels().1.as_deref(), Some("Just now"));
    let wait = bar.tester.model().wake.due_in().expect("a timer is armed");
    assert!(wait <= Duration::from_secs(2), "{wait:?}");
    // The two seconds go by for the time of day, and the timer, which still
    // has its own, is what turns the minute.
    wake::sleep(SignedDuration::from_secs(2));

    wait_until("the minute to turn", || {
        bar.labels().1.as_deref() == Some("1 minute ago")
    });
    // And it armed the next, a minute away.
    let wait = bar.tester.model().wake.due_in().expect("the next timer");
    assert!(
        wait > Duration::from_secs(50) && wait <= Duration::from_secs(60),
        "{wait:?}"
    );
}

#[gtk::test]
fn where_there_is_no_time_to_keep_there_is_no_timer() {
    for status in [
        CoreStatus::nothing(),
        sync_off(),
        token_stopped(1),
        connected(None),
        keyring_locked(),
    ] {
        let bar = open(status);
        assert_eq!(bar.tester.model().wake.due_in(), None);
    }
}

#[gtk::test]
fn a_timer_that_has_nothing_left_to_do_is_taken_away() {
    let bar = open(connected(Some(120)));
    assert!(bar.tester.model().wake.due_in().is_some());

    bar.say(CoreStatus::nothing());

    assert_eq!(bar.tester.model().wake.due_in(), None);
}

#[gtk::test]
fn events_that_change_nothing_do_not_move_the_timer() {
    let bar = open(connected(Some(120)));
    let first = bar.tester.model().wake.due_in().expect("a timer");
    let mut status = running(connected(Some(120)));
    // A pull that reads many pages says its progress many times.
    for read in 0..200 {
        status.activity = Activity::Receiving { read, total: 200 };
        bar.say(status.clone());
    }
    // The spinner's own timer came and went; with the cycle over, the one of
    // the clock is where it was.
    bar.say(connected(Some(120)));
    wait_until("the spinner to be gone", || bar.control() == "sync");
    let later = bar.tester.model().wake.due_in().expect("a timer");
    assert!(
        later.abs_diff(first) < Duration::from_secs(3),
        "{first:?} and {later:?}"
    );
}

#[gtk::test]
fn a_bar_that_is_not_on_screen_keeps_no_clock_and_is_read_again_when_it_comes_back() {
    let bar = open(connected(Some(30)));
    assert!(bar.tester.model().wake.due_in().is_some());

    bar.tester.send_input(Input::Shown(false));
    bar.tester.process_events();
    assert_eq!(bar.tester.model().wake.due_in(), None);

    // A long while later, with the machine asleep or the pane away.
    bar.say(connected(Some(30 + 7_200)));
    bar.tester.send_input(Input::Shown(true));
    bar.tester.process_events();
    assert_eq!(bar.labels().1.as_deref(), Some("2 hours ago"));
    assert!(bar.tester.model().wake.due_in().is_some());
}

#[gtk::test]
fn the_real_pane_going_away_and_coming_back_tells_the_bar() {
    let bar = open(connected(Some(30)));
    bar.tester.widget().set_visible(false);
    wait_until("the bar to know", || !bar.tester.model().mapped);
    assert_eq!(bar.tester.model().wake.due_in(), None);

    bar.tester.widget().set_visible(true);
    wait_until("the bar to know", || bar.tester.model().mapped);
    assert!(bar.tester.model().wake.due_in().is_some());
}

// --- What the bar is made of ---------------------------------------------------------

#[gtk::test]
fn the_buttons_have_a_tooltip_with_their_name_and_key_and_the_name_is_their_label() {
    let bar = open(connected(Some(120)));
    for id in [Id::SyncNow, Id::ConnectInstapaperAgain] {
        let button = bar.button(id);
        let tooltip = button.tooltip_markup().expect("a tooltip");
        assert!(tooltip.starts_with(&id.label()), "{tooltip}");
        assert!(gtk::test_accessible_has_property(
            &button,
            gtk::AccessibleProperty::Label
        ));
    }
    assert!(bar
        .button(Id::SyncNow)
        .tooltip_markup()
        .expect("a tooltip")
        .contains("Ctrl+R"));
}

#[test]
fn the_rows_wait_as_the_design_asks() {
    let now = Timestamp::now();
    let syncing = Standing::Syncing {
        last_sync: Some(now),
    };
    let calm = Standing::InSync { last_sync: now };
    let (busy, quiet, other) = (syncing.kind(), calm.kind(), Standing::NoAccount.kind());
    assert_eq!(Standing::NeverSynced.kind(), quiet);
    assert_eq!(<Standing as Smooth>::wait(quiet, busy).delay, SPINNER_AFTER);
    assert_eq!(<Standing as Smooth>::wait(busy, quiet).hold, SPINNER_STAYS);
    // What the person must know is not held back, going or coming.
    assert_eq!(<Standing as Smooth>::wait(busy, other), Wait::default());
    assert_eq!(<Standing as Smooth>::wait(other, quiet), Wait::default());
    assert_eq!(<Standing as Smooth>::wait(quiet, other), Wait::default());
}

// --- What the review found ----------------------------------------------------

/// What the bar reads and offers, as one line, to see it change.
fn look(bar: &Harness) -> String {
    let (first, second) = bar.labels();
    format!(
        "{first} | {} | {} | {}",
        second.unwrap_or_default(),
        bar.control(),
        bar.button(Id::SyncNow).is_sensitive()
    )
}

/// Runs `steps` of (what the core says, how long to look at the bar), and
/// returns how many times the bar changed what it shows.
fn changes_over(bar: &Harness, steps: &[(CoreStatus, u64)]) -> usize {
    let mut last = look(bar);
    let mut changes = 0;
    for (status, ms) in steps {
        bar.say(status.clone());
        let end = std::time::Instant::now() + Duration::from_millis(*ms);
        while std::time::Instant::now() < end {
            pause(Duration::from_millis(5));
            let now = look(bar);
            if now != last {
                changes += 1;
                last = now;
            }
        }
    }
    changes
}

#[gtk::test]
fn cycles_one_after_the_other_with_an_instant_of_rest_between_are_one_spinner() {
    // A push that cuts the downloads goes through "idle" between two cycles.
    let bar = open(connected(Some(1_800)));
    let busy = running(connected(Some(1_800)));
    bar.say(busy.clone());
    wait_until("the spinner", || bar.control() == "spinner");

    let mut steps = Vec::new();
    for _ in 0..4 {
        steps.push((connected(Some(0)), 120));
        steps.push((busy.clone(), 150));
    }
    assert_eq!(changes_over(&bar, &steps), 0, "no \"Synced\" in between");
    assert_eq!(bar.first(), "Syncing with Instapaper…");
}

#[gtk::test]
fn a_network_that_comes_and_goes_each_second_does_not_move_the_bar() {
    let bar = open(connected(Some(1_800)));
    let busy = running(connected(Some(1_800)));
    bar.say(busy.clone());
    wait_until("the spinner", || bar.control() == "spinner");

    let mut steps = Vec::new();
    for _ in 0..4 {
        steps.push((offline(busy.clone()), 800));
        steps.push((busy.clone(), 800));
    }
    assert_eq!(changes_over(&bar, &steps), 0);
    assert_eq!(bar.control(), "spinner");

    // And when it stays away, the bar says so after the same time as the
    // banner, and the button is off while it does.
    bar.say(offline(connected(Some(1_800))));
    wait_until("the bar to say offline", || {
        !bar.button(Id::SyncNow).is_sensitive()
    });
    assert_eq!(bar.control(), "sync");
}

#[gtk::test]
fn the_spinner_turns_in_the_button_and_the_focus_stays_where_it_was() {
    let bar = open(connected(Some(120)));
    let button = bar.button(Id::SyncNow);
    button.grab_focus();
    let focused = |bar: &Harness| {
        gtk::prelude::GtkWindowExt::focus(&bar.window)
            .is_some_and(|focus| focus == *button.upcast_ref::<gtk::Widget>())
    };
    wait_until("the focus", || focused(&bar));

    bar.button(Id::SyncNow).emit_clicked();
    bar.say(running(connected(Some(120))));
    assert_eq!(bar.control(), "spinner");
    assert!(
        focused(&bar),
        "the button is still there, and has the focus"
    );
    assert!(button.is_sensitive());

    bar.say(connected(Some(0)));
    wait_until("the spinner to leave", || bar.control() == "sync");
    assert!(focused(&bar), "and after it");
    // Space would press the one button it was on: the same, and not another.
    assert!(bar.button(Id::SyncNow).has_css_class("status-sync-now"));
}

#[gtk::test]
fn a_click_on_the_button_while_the_spinner_turns_asks_for_nothing_more() {
    let bar = open(connected(Some(120)));
    bar.say(running(connected(Some(120))));
    wait_until("the spinner", || bar.control() == "spinner");
    assert!(!bar.button(Id::SyncNow).can_target());
}

#[gtk::test]
fn a_keyring_that_cannot_be_read_is_off_while_offline_and_the_banner_does_not_promise() {
    let bar = open(offline(keyring_locked()));

    assert_eq!(bar.control(), "sync");
    assert!(!bar.button(Id::SyncNow).is_sensitive());
    assert!(!bar.action_enabled());
    // The change of the network alone brings it back.
    bar.say(keyring_locked());
    assert!(bar.action_enabled());
}

#[gtk::test]
fn the_token_that_stopped_makes_sync_now_open_the_accounts_and_ask_nothing_of_the_core() {
    let bar = open(token_stopped(3));
    assert!(bar.action_enabled());

    // Ctrl+R, the item of Main Menu: the same action as the button.
    ActionGroupExt::activate_action(&bar.window, "sync-now", None);
    bar.tester.process_events();

    assert_eq!(
        *bar.fired.borrow(),
        [Id::SyncNow, Id::ConnectInstapaperAgain]
    );
    assert_eq!(bar.script.on.sync_now.times(), 0);
}

#[gtk::test]
fn the_spinner_comes_on_the_exact_timer_and_not_on_one_of_whole_seconds() {
    let bar = open(connected(Some(1_800)));
    assert!(!bar.tester.model().wake.is_exact(), "only the minute turns");
    bar.say(running(connected(Some(1_800))));

    let due = bar.tester.model().wake.due_in().expect("a timer is armed");
    assert!(due <= SPINNER_AFTER, "{due:?}");
    assert!(bar.tester.model().wake.is_exact());
}

#[gtk::test]
fn the_token_that_stopped_is_told_to_a_screen_reader_once_and_nothing_else_is() {
    let bar = open(connected(Some(120)));
    bar.say(running(connected(Some(120))));
    wait_until("the spinner", || bar.control() == "spinner");
    bar.say(offline(connected(Some(120))));
    bar.say(connected(Some(0)));
    assert_eq!(announce::said(), [], "a cycle, a network: nothing");

    bar.say(token_stopped(2));
    bar.say(token_stopped(3));
    bar.say(token_stopped(3));
    let told = "Instapaper needs a new token";
    assert_eq!(
        announce::said(),
        [(told.to_owned(), gtk::AccessibleAnnouncementPriority::Medium)]
    );
    // It goes and comes again: told again, as it is news again.
    bar.say(connected(Some(0)));
    bar.say(token_stopped(1));
    assert_eq!(announce::said().len(), 2);
}

#[gtk::test]
fn the_time_is_read_again_when_the_window_becomes_the_one_in_use() {
    let bar = open(connected(Some(5)));
    wait_until("the bar to know its window", || {
        bar.tester.model().window.is_some()
    });
    wait_until("the window to be in use", || bar.window.is_active());
    bar.tester.process_events();

    // The machine sleeps: no timer and no event says so.
    wake::sleep(SignedDuration::from_hours(3));
    bar.tester.process_events();
    assert_eq!(bar.labels().1.as_deref(), Some("Just now"));

    bar.window.notify("is-active");
    bar.tester.process_events();
    assert_eq!(bar.labels().1.as_deref(), Some("3 hours ago"));
}

#[gtk::test]
fn the_bar_is_a_group_for_a_screen_reader() {
    let bar = open(connected(Some(120)));
    assert_eq!(
        bar.tester.widget().accessible_role(),
        gtk::AccessibleRole::Group
    );
}

// --- The cycle that the person asked for -----------------------------------------

fn ended(problem: Option<Problem>) -> Input {
    Input::Core(Event::Sync(lectern_core::facade::events::SyncEvent::Ended(
        lectern_core::facade::state::SyncSummary {
            problem,
            ..Default::default()
        },
    )))
}

fn began() -> Input {
    Input::Core(Event::Sync(
        lectern_core::facade::events::SyncEvent::Started,
    ))
}

#[gtk::test]
fn a_sync_that_the_person_asked_for_and_that_failed_says_why_once() {
    let bar = open(connected(Some(120)));
    bar.button(Id::SyncNow).emit_clicked();
    wait_until("the core to be asked", || {
        bar.script.on.sync_now.times() == 1
    });

    bar.tester.send_input(began());
    bar.tester.send_input(ended(Some(Problem::ServerFailing)));
    bar.notices.wait_for(1);
    assert_eq!(
        bar.notices.all(),
        [Notice::plain(
            core_words::problem(&Problem::ServerFailing).expect("words")
        )]
    );

    // The next cycle, periodic, fails in silence.
    bar.tester.send_input(began());
    bar.tester.send_input(ended(Some(Problem::ServerFailing)));
    bar.tester.process_events();
    pause(Duration::from_millis(50));
    assert_eq!(bar.notices.all().len(), 1);
}

#[gtk::test]
fn instapaper_out_of_reach_with_the_network_there_is_said_since_no_banner_does() {
    let bar = open(connected(Some(120)));
    bar.button(Id::SyncNow).emit_clicked();
    bar.tester.send_input(began());
    bar.tester.send_input(ended(Some(Problem::Offline)));
    bar.notices.wait_for(1);
    assert_eq!(
        bar.notices.all(),
        [Notice::plain("Lectern could not reach Instapaper.")]
    );
}

#[gtk::test]
fn the_cycle_after_the_one_that_ran_answers_a_click_and_a_reload_forgets_it() {
    let bar = open(running(connected(Some(120))));
    ActionGroupExt::activate_action(&bar.window, "sync-now", None);
    bar.tester.send_input(ended(None));
    bar.tester.send_input(began());
    bar.tester.send_input(ended(Some(Problem::ServerFailing)));
    bar.notices.wait_for(1);

    // The end of the next one is lost among the events that were missed.
    bar.say(connected(Some(0)));
    bar.button(Id::SyncNow).emit_clicked();
    bar.tester.send_input(began());
    bar.tester.send_input(Input::Core(Event::Reload));
    bar.tester.send_input(began());
    bar.tester.send_input(ended(Some(Problem::ServerFailing)));
    bar.tester.process_events();
    pause(Duration::from_millis(50));
    assert_eq!(bar.notices.all().len(), 1);
}

#[gtk::test]
fn the_cycles_that_nobody_asked_for_stay_silent_with_any_problem() {
    let bar = open(connected(Some(120)));
    for problem in [
        Problem::Suspended,
        Problem::ServerFailing,
        Problem::Internal,
        Problem::RateLimited { until: None },
    ] {
        bar.tester.send_input(began());
        bar.tester.send_input(ended(Some(problem)));
    }
    bar.tester.process_events();
    pause(Duration::from_millis(50));
    assert_eq!(bar.notices.all(), []);
}

#[gtk::test]
fn a_failed_sync_that_the_screens_already_say_is_not_said_again() {
    let bar = open(connected(Some(120)));
    for problem in [Problem::TokenRefused, Problem::ParseQuota] {
        bar.button(Id::SyncNow).emit_clicked();
        bar.tester.send_input(began());
        bar.tester.send_input(ended(Some(problem)));
    }
    bar.tester.process_events();
    pause(Duration::from_millis(50));
    assert_eq!(bar.notices.all(), []);
}

#[gtk::test]
fn a_cycle_that_was_cut_failed_with_a_panic_or_ended_clean_each_ends_the_errand() {
    let bar = open(connected(Some(120)));
    bar.button(Id::SyncNow).emit_clicked();
    bar.tester.send_input(began());
    bar.tester.send_input(Input::Core(Event::Sync(
        lectern_core::facade::events::SyncEvent::Failed(Problem::Internal),
    )));
    bar.notices.wait_for(1);
    assert_eq!(
        bar.notices.all(),
        [Notice::plain(
            core_words::problem(&Problem::Internal).expect("words")
        )]
    );
}
