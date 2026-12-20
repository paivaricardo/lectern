// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The pictures of the Accounts page, one for each state the design draws,
//! wide, medium and narrow, light and dark, in `_build/pictures/` (ignored by
//! git). Each is put beside `design/screenshots/preferences/` by whoever
//! reviews the screen.

use super::*;
use crate::testing::display::Look;
use crate::testing::picture::{self, SHOTS};

/// Takes the six pictures of the state on screen, named `preferences-<state>`.
fn photograph(rig: &Rig, state: &str) {
    for shot in SHOTS {
        for look in [Look::Light, Look::Dark] {
            let picture = picture::photograph(
                &rig.window,
                shot,
                look,
                &format!("preferences-accounts-{state}"),
            );
            assert!(picture.colors > 10, "{state}: the picture is blank");
        }
    }
}

/// A toast of the dialog, as the window puts it there.
fn toast(rig: &Rig, notice: &Notice) {
    let toast = adw::Toast::new(&notice.text);
    toast.set_use_markup(false);
    toast.set_timeout(0);
    match &notice.button {
        Some(Button::Undo(_)) => toast.set_button_label(Some("Undo")),
        Some(Button::TryAgain) => toast.set_button_label(Some("Try Again")),
        _ => {}
    }
    rig.preferences.widget().add_toast(toast);
    rig.settle();
}

#[gtk::test]
fn the_states_of_the_account_in_pictures() {
    // Disconnected.
    let rig = rig();
    photograph(&rig, "disconnected");

    drop(rig);

    // Refused, and offline, with their toasts.
    let rig = self::rig();
    rig.script.on.connect.fail(FacadeError::InvalidToken);
    rig.type_token(FAKE);
    rig.connect();
    rig.wait_for_notices(1);
    toast(&rig, &rig.notices.all()[0]);
    photograph(&rig, "refused");
    drop(rig);

    let rig = self::rig();
    rig.script.on.connect.fail(FacadeError::Offline);
    rig.type_token(FAKE);
    rig.connect();
    rig.wait_for_notices(1);
    toast(&rig, &rig.notices.all()[0]);
    photograph(&rig, "offline");
    drop(rig);

    // Connected, and not syncing.
    let rig = rig_with(connected(true, Token::Working));
    photograph(&rig, "connected");
    drop(rig);
    let rig = rig_with(connected(false, Token::Working));
    photograph(&rig, "connected-off");
    drop(rig);

    // The token stopped working.
    let mut stopped = connected(true, Token::Refused);
    stopped.waiting = 5;
    let rig = rig_with(stopped);
    photograph(&rig, "expired");
    drop(rig);

    // Disconnected with copies, and the toast of the disconnect.
    let rig = rig_with(kept(5));
    toast(
        &rig,
        &Notice::disconnected(
            "Instapaper disconnected",
            rig.script.entry(UndoKind::Disconnect),
        ),
    );
    photograph(&rig, "undo");
    drop(rig);

    // The question of the saved articles.
    let rig = rig_with(connected(false, Token::Working));
    rig.script
        .on
        .set_sync
        .answer(unsynced(vec![ItemId(4), ItemId(2), ItemId(1)]));
    rig.switch().set_active(true);
    wait_until("the alert", || !rig.no_pending_question());
    wait_until("the alert to show", || rig.pending_alert().is_mapped());
    photograph(&rig, "saved-articles");
}

/// The two states with a spinner on screen. It never stops, and the headless
/// display then holds a frame for seconds, up to two minutes: more than a wait
/// has patience for. So these are taken by hand, before a review:
/// `make test TEST_ARGS='-p lectern-gtk with_a_spinner -- --ignored'`.
#[gtk::test]
#[ignore = "a spinner on the headless display takes minutes: by hand"]
fn the_states_with_a_spinner_in_pictures() {
    // Connecting: the field filled, the answer held.
    let rig = rig();
    let gate = connecting(&rig);
    photograph(&rig, "connecting");
    drop(gate);
    drop(rig);

    // Another account: "Connecting…" stays behind the alert.
    let rig = rig_with(kept(5));
    other(&rig);
    wait_until("the alert", || rig.asking_alert().is_mapped());
    photograph(&rig, "other-account");
}
