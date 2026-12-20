// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The pictures of the status and of the banner in the whole window, to put
//! beside the approved ones in `design/screenshots/shell/`. They go to
//! `_build/pictures/` and not into git.

use std::time::Duration;

use jiff::{SignedDuration, Timestamp};
use lectern_core::facade::state::{Account, Activity, Network, Status as CoreStatus, Token};
use relm4::gtk;
use relm4::gtk::gio::prelude::ActionGroupExt;
use relm4::gtk::prelude::{GtkWindowExt, WidgetExt};

use crate::contract::{Area, INBOX};
use crate::testing::display::{resize, run_for, start_application, wait_for_frames, Look};
use crate::testing::fixture::Fixture;
use crate::testing::picture::{self, SHOTS};
use crate::testing::ComponentTester;
use crate::window::{Init, Window};

fn connected(last: i64) -> CoreStatus {
    CoreStatus {
        account: Account::Connected {
            username: None,
            sync: true,
            last_sync: Some(Timestamp::now() - SignedDuration::from_secs(last)),
            token: Token::Working,
        },
        activity: Activity::Idle,
        network: Network::Online,
        waiting: 0,
        problem: None,
    }
}

fn states() -> Vec<(&'static str, CoreStatus)> {
    let mut offline = connected(120);
    offline.network = Network::Offline;
    let mut stopped = connected(300);
    if let Account::Connected { token, .. } = &mut stopped.account {
        *token = Token::Refused;
    }
    stopped.waiting = 5;
    let mut paused = connected(300);
    if let Account::Connected { sync, .. } = &mut paused.account {
        *sync = false;
    }
    vec![
        ("status-in-sync", connected(120)),
        ("status-offline", offline),
        ("status-token", stopped),
        ("status-paused", paused),
        ("status-no-account", CoreStatus::nothing()),
    ]
}

#[gtk::test]
fn the_five_still_rows_in_pictures() {
    photograph(states());
}

/// The row that turns. Its spinner never stops, and the headless display then
/// holds a frame for seconds, up to two minutes, so it is taken by hand:
/// `make test TEST_ARGS='-p lectern-gtk with_a_spinner -- --ignored'`.
#[gtk::test]
#[ignore = "a spinner on the headless display takes minutes: by hand"]
fn the_row_with_a_spinner_in_pictures() {
    let mut syncing = connected(30 * 60);
    syncing.activity = Activity::Receiving { read: 3, total: 10 };
    photograph(vec![("status-syncing", syncing)]);
}

fn photograph(states: Vec<(&'static str, CoreStatus)>) {
    start_application();
    for (name, status) in states {
        let fixture = Fixture::with_library();
        let (core, script) = fixture.scripted();
        *script.status.lock().expect("a lock") = Some(status);
        let shell = ComponentTester::<Window>::launch_keeping(
            Init {
                area: Area::ToRead,
                view: INBOX,
                core,
                settings: None,
            },
            fixture,
        );
        let window = shell.widget().clone();
        window.present();
        crate::testing::display::wait_until("the window", || window.is_mapped());
        run_for(Duration::from_millis(100));

        for shot in SHOTS {
            for look in [Look::Light, Look::Dark] {
                resize(&window, shot.width, shot.height);
                look.apply();
                // The sections pane: beside the list when wide, over it when
                // medium, a page of its own when narrow.
                if shot.width < 1400 {
                    ActionGroupExt::activate_action(&window, "toggle-sidebar", None);
                }
                wait_for_frames(&window, 3);
                picture::save(&window, &format!("{name}-{}-{}", shot.name, look.name()));
                if shot.width < 1400 {
                    ActionGroupExt::activate_action(&window, "toggle-sidebar", None);
                    wait_for_frames(&window, 2);
                }
            }
        }
    }
}
