// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The banner of "no connection": what it says, when it comes and goes, and
//! what it tells the core.

use std::sync::Arc;

use jiff::Timestamp;
use lectern_core::facade::state::{Account, Activity, Token};
use relm4::gtk;

use super::*;
use crate::testing::display::{run_for, start_application, wait_until};
use crate::testing::fixture::Fixture;
use crate::testing::scripted::Script;
use crate::testing::ComponentTester;

fn status(network: Network, connected: bool) -> CoreStatus {
    CoreStatus {
        account: if connected {
            Account::Connected {
                username: None,
                sync: true,
                last_sync: Some(Timestamp::now()),
                token: Token::Working,
            }
        } else {
            Account::None
        },
        activity: Activity::Idle,
        network,
        waiting: 0,
        problem: None,
    }
}

struct Open {
    tester: ComponentTester<Offline>,
    script: Arc<Script>,
}

fn open(first: CoreStatus) -> Open {
    start_application();
    let fixture = Fixture::new();
    let (core, script) = fixture.scripted();
    *script.status.lock().expect("a lock") = Some(first);
    let (toasts, _notices) = crate::testing::fixture::Notices::collect();
    let tester = ComponentTester::<Offline>::launch_keeping(
        Init {
            services: Services { core, toasts },
        },
        fixture,
    );
    Open { tester, script }
}

impl Open {
    fn say(&self, status: CoreStatus) {
        *self.script.status.lock().expect("a lock") = Some(status.clone());
        self.tester.send_input(Input::Core(Event::Status(status)));
        self.tester.process_events();
    }

    fn revealed(&self) -> bool {
        self.tester.widget().is_revealed()
    }

    fn title(&self) -> String {
        self.tester.widget().title().to_string()
    }
}

fn the_system_says(available: bool) {
    gio::NetworkMonitor::default().emit_by_name::<()>("network-changed", &[&available]);
}

#[test]
fn the_link_is_what_the_status_says_and_whether_the_changes_will_follow() {
    assert_eq!(link_of(&status(Network::Online, true)), Link::Up);
    assert_eq!(
        link_of(&status(Network::Offline, true)),
        Link::Down {
            changes_follow: true
        }
    );
    // Nothing to send, and nothing to promise.
    assert_eq!(
        link_of(&status(Network::Offline, false)),
        Link::Down {
            changes_follow: false
        }
    );
    // A token that stopped is not mended by the network.
    let mut stopped = status(Network::Offline, true);
    if let Account::Connected { token, .. } = &mut stopped.account {
        *token = Token::Refused;
    }
    assert_eq!(
        link_of(&stopped),
        Link::Down {
            changes_follow: false
        }
    );
}

#[test]
fn the_words_of_the_banner_promise_only_what_will_happen() {
    assert_eq!(title(Link::Up), None);
    assert_eq!(
        title(Link::Down {
            changes_follow: true
        })
        .as_deref(),
        Some("You’re offline. Changes sync when you reconnect.")
    );
    assert_eq!(
        title(Link::Down {
            changes_follow: false
        })
        .as_deref(),
        Some("You’re offline.")
    );
}

#[test]
fn the_monitor_says_online_or_offline_to_the_core_in_its_own_type() {
    assert_eq!(network_of(true), Network::Online);
    assert_eq!(network_of(false), Network::Offline);
}

#[test]
fn a_link_that_goes_down_waits_a_second_and_one_that_comes_back_waits_a_second_and_a_half() {
    let down = Link::Down {
        changes_follow: true,
    };
    assert_eq!(Link::wait(Side::Up, Side::Down).delay, SHOWS_AFTER);
    assert_eq!(Link::wait(Side::Down, Side::Up).delay, GOES_AFTER);
    // The words changing under a banner that is out are not a reason to wait.
    assert_eq!(down.kind(), Side::Down);
    assert_eq!(Link::wait(Side::Down, Side::Down), Wait::default());
}

#[gtk::test]
fn the_banner_is_away_while_there_is_a_network() {
    let banner = open(status(Network::Online, true));

    assert!(!banner.revealed());
    assert_eq!(
        banner.tester.widget().button_label(),
        None,
        "Try Again belongs to the preferences"
    );
}

#[gtk::test]
fn a_banner_that_opens_offline_is_there_at_once_and_says_what_follows() {
    let banner = open(status(Network::Offline, true));
    banner.tester.process_events();

    assert!(banner.revealed());
    assert_eq!(
        banner.title(),
        "You’re offline. Changes sync when you reconnect."
    );
}

#[gtk::test]
fn with_no_account_the_banner_does_not_promise_a_sync() {
    let banner = open(status(Network::Offline, false));
    banner.tester.process_events();

    assert!(banner.revealed());
    assert_eq!(banner.title(), "You’re offline.");
}

#[gtk::test]
fn a_blink_of_the_link_is_not_a_banner() {
    let banner = open(status(Network::Online, true));

    for _ in 0..5 {
        banner.say(status(Network::Offline, true));
        run_for(Duration::from_millis(100));
        banner.say(status(Network::Online, true));
        run_for(Duration::from_millis(100));
    }
    run_for(SHOWS_AFTER + Duration::from_millis(200));

    assert!(!banner.revealed());
    assert_eq!(
        banner.tester.model().wake.due_in(),
        None,
        "nothing left to wake for"
    );
}

#[gtk::test]
fn a_lasting_offline_comes_after_a_second_and_goes_after_the_link_has_held() {
    let banner = open(status(Network::Online, true));

    banner.say(status(Network::Offline, true));
    assert!(!banner.revealed());
    wait_until("the banner", || banner.revealed());

    // It comes back for a moment: the banner stays.
    banner.say(status(Network::Online, true));
    run_for(Duration::from_millis(200));
    assert!(banner.revealed());
    banner.say(status(Network::Offline, true));
    run_for(GOES_AFTER + Duration::from_millis(300));
    assert!(banner.revealed(), "the blink did not take it away");

    banner.say(status(Network::Online, true));
    wait_until("the banner to go", || !banner.revealed());
    // It leaves with its sentence, and does not empty itself on the way out.
    assert_eq!(
        banner.title(),
        "You’re offline. Changes sync when you reconnect."
    );
}

#[gtk::test]
fn a_long_tangle_of_changes_ends_as_the_core_says() {
    let banner = open(status(Network::Online, true));
    let mut seed = 5_u64;
    let mut last = Network::Online;
    for _ in 0..300 {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        last = if (seed >> 40).is_multiple_of(3) {
            Network::Offline
        } else {
            Network::Online
        };
        banner.say(status(last, (seed >> 50).is_multiple_of(2)));
        banner.say(status(last, (seed >> 50).is_multiple_of(2)));
    }
    banner.say(status(Network::Offline, true));
    wait_until("the banner", || banner.revealed());
    assert_eq!(
        banner.title(),
        "You’re offline. Changes sync when you reconnect."
    );
    banner.say(status(Network::Online, true));
    wait_until("the banner to go", || !banner.revealed());
    let _ = last;
}

#[gtk::test]
fn the_core_is_told_the_network_at_the_start_and_at_each_change_and_only_then() {
    let banner = open(status(Network::Online, true));
    let monitor = gio::NetworkMonitor::default();
    assert_eq!(
        banner.script.on.set_network.asked(),
        [network_of(monitor.is_network_available())]
    );
    let before = banner.script.on.set_network.times();

    // The system says the same twice, and then the other thing, and back.
    the_system_says(monitor.is_network_available());
    assert_eq!(
        banner.script.on.set_network.times(),
        before,
        "no news, no call"
    );
    the_system_says(false);
    the_system_says(false);
    assert_eq!(
        banner.script.on.set_network.last_asked(),
        Some(Network::Offline)
    );
    let after_offline = banner.script.on.set_network.times();
    the_system_says(true);
    assert_eq!(
        banner.script.on.set_network.last_asked(),
        Some(Network::Online)
    );
    assert!(banner.script.on.set_network.times() <= after_offline + 1);
}

#[gtk::test]
fn a_banner_that_is_gone_stops_listening_to_the_system() {
    let banner = open(status(Network::Online, true));
    let script = Arc::clone(&banner.script);
    let before = script.on.set_network.times();

    drop(banner);
    // The shutdown of a component is a message that the loop must run.
    run_for(Duration::from_millis(100));
    the_system_says(false);
    the_system_says(true);

    assert_eq!(script.on.set_network.times(), before);
}

#[gtk::test]
fn the_banner_is_told_to_a_screen_reader_once_as_it_comes_and_not_when_it_goes() {
    let banner = open(status(Network::Online, true));
    banner.say(status(Network::Offline, true));
    wait_until("the banner", || banner.revealed());
    banner.say(status(Network::Offline, true));
    banner.say(status(Network::Offline, false));
    assert_eq!(
        announce::said(),
        [(
            "You’re offline. Changes sync when you reconnect.".to_owned(),
            gtk::AccessibleAnnouncementPriority::Low
        )]
    );

    banner.say(status(Network::Online, true));
    wait_until("the banner to go", || !banner.revealed());
    assert_eq!(announce::said().len(), 1);
}

#[gtk::test]
fn a_timer_that_is_over_leaves_no_timer_behind() {
    let banner = open(status(Network::Online, true));
    banner.say(status(Network::Offline, true));
    assert!(banner.tester.model().wake.due_in().is_some());
    wait_until("the banner", || banner.revealed());
    wait_until("the timer to be forgotten", || {
        banner.tester.model().wake.due_in().is_none()
    });
}
