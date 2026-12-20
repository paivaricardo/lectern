// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The pictures of the popover and of the dialog, to put beside the mockup's
//! (`popover=tags-popover`, in `design/mockups/shell.html`). They go to
//! `_build/pictures/` and not into git.
//!
//! A popover is a surface of its own, so its picture is the popover alone, at
//! the three sizes of the window it hangs from (the button is in the header,
//! and at the bottom when the window is narrow). The dialog is in the window.

use relm4::gtk;

use super::*;
use crate::testing::display::{resize, run_for, wait_for_frames, Look};
use crate::testing::picture::{self, Shot, SHOTS};

/// Photographs the popover in each state of `states`, at each size and in each
/// look. A state is its name and the article it is open on.
fn photograph_popover(states: &[(&str, &str)]) {
    for shot in SHOTS {
        let rig = build_at(false, shot.name == "narrow");
        resize(&rig.window, shot.width, shot.height);
        for look in [Look::Light, Look::Dark] {
            look.apply();
            for (name, title) in states {
                let item = article(&rig, title);
                rig.open(item);
                run_for(std::time::Duration::from_millis(250));
                wait_for_frames(&rig.window, 3);
                // Typing waits for the answer of the core, which shows the
                // suggestions.
                rig.settle();
                wait_for_frames(&rig.window, 2);
                picture::save(
                    &rig.popover(),
                    &format!("tags-{name}-{}-{}", shot.name, look.name()),
                );
                rig.popover().popdown();
                wait_until("the popover to close", || !rig.popover().is_visible());
                rig.send(Input::Item(None));
            }
        }
    }
}

#[gtk::test]
fn the_popover_in_pictures() {
    photograph_popover(&[
        ("with-tags", sample::FAVORITE_ON_THE_WAY),
        ("no-tags", sample::FINISHED_LONG_TITLE),
    ]);
}

/// The popover with something typed, and with many tags: both need the
/// popover to be open first.
#[gtk::test]
fn the_popover_with_typing_and_with_forty_tags_in_pictures() {
    for shot in SHOTS {
        let rig = build_at(false, shot.name == "narrow");
        resize(&rig.window, shot.width, shot.height);
        let many = article(&rig, sample::FINISHED_LONG_TITLE);
        for number in 0..40 {
            rig.tag_elsewhere(many, &format!("tag number {number:02}"));
        }
        let other = article(&rig, sample::PLAIN);
        for look in [Look::Light, Look::Dark] {
            look.apply();
            for (name, item, text) in [("typing", other, Some("gard")), ("forty", many, None)] {
                rig.open(item);
                if let Some(text) = text {
                    rig.type_in(text);
                    rig.wait_for_offer(&["Create “gard”", "garden"]);
                } else {
                    wait_until("the chips", || rig.chips().len() == 40);
                }
                run_for(std::time::Duration::from_millis(250));
                wait_for_frames(&rig.window, 3);
                picture::save(
                    &rig.popover(),
                    &format!("tags-{name}-{}-{}", shot.name, look.name()),
                );
                rig.popover().popdown();
                wait_until("the popover to close", || !rig.popover().is_visible());
                rig.send(Input::Item(None));
            }
        }
    }
}

/// The dialog of Rename Tag… in the window, as it is asked and when the name
/// is refused.
#[gtk::test]
fn the_rename_dialog_in_pictures() {
    for shot in SHOTS {
        let rig = build_at(false, shot.name == "narrow");
        for look in [Look::Light, Look::Dark] {
            rig.rename_menu("essays");
            photograph(&rig, shot, look, "tags-rename");
            rig.type_name("garden");
            rig.rename_button().emit_clicked();
            let problem = rig.rename_problem();
            wait_until("the sentence", || problem.is_visible());
            photograph(&rig, shot, look, "tags-rename-refused");
            rig.cancel();
            wait_until("the dialog to go", || !rig.is_dialog_open());
        }
    }
}

/// Rename while it works: its spinner turns for as long as the answer is held.
/// The headless display holds a frame for seconds when a spinner is on screen,
/// so it is taken by hand: `make test TEST_ARGS='-p lectern-gtk
/// the_rename_dialog_that_works -- --ignored'`.
#[gtk::test]
#[ignore = "a spinner on the headless display takes minutes: by hand"]
fn the_rename_dialog_that_works_in_pictures() {
    for shot in SHOTS {
        let rig = build_at(true, shot.name == "narrow");
        let gate = rig.script().on.rename_tag.hold();
        for look in [Look::Light, Look::Dark] {
            rig.rename_menu("essays");
            rig.type_name("writing");
            rig.rename_button().emit_clicked();
            wait_until("the question", || gate.waiting() >= 1);
            photograph(&rig, shot, look, "tags-rename-working");
            rig.cancel();
            wait_until("the dialog to go", || !rig.is_dialog_open());
        }
    }
}

fn photograph(rig: &Rig, shot: Shot, look: Look, stem: &str) {
    resize(&rig.window, shot.width, shot.height);
    look.apply();
    wait_for_frames(&rig.window, 3);
    picture::save(
        &rig.window,
        &format!("{stem}-{}-{}", shot.name, look.name()),
    );
}
