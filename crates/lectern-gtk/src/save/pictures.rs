// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The pictures of the popover, to put beside `shell-save-light.png` and the
//! `preferences-save-*` ones of `design/screenshots/`. They go to
//! `_build/pictures/` and not into git.

use lectern_core::facade::state::Status;
use relm4::gtk;
use relm4::gtk::prelude::*;

use super::tests::{connected, rig, working, Rig};
use crate::testing::display::{resize, wait_for_frames, wait_until, Look};
use crate::testing::picture::{self, SHOTS};

use lectern_core::facade::state::Token;

/// Whether the widget draws something now: what `picture::save` needs.
fn drew(widget: &gtk::Popover) -> bool {
    let paintable = gtk::WidgetPaintable::new(Some(widget));
    let snapshot = gtk::Snapshot::new();
    paintable.snapshot(
        &snapshot,
        f64::from(widget.width()),
        f64::from(widget.height()),
    );
    snapshot.to_node().is_some()
}

fn forms() -> [(&'static str, Status); 3] {
    [
        ("save-also", working()),
        ("save-waits", connected(true, Token::Refused)),
        ("save-plain", Status::nothing()),
    ]
}

fn photograph(rig: &Rig, name: &str, look: Look) {
    look.apply();
    wait_for_frames(&rig.window, 2);
    wait_for_frames(&rig.popover(), 3);
    // A restyle can leave the popover with nothing drawn for a frame or two.
    wait_until("the popover to be drawn", || drew(&rig.popover()));
    let picture = picture::save(&rig.popover(), &format!("{name}-{}", look.name()));
    assert!(picture.colors > 5, "{name}: a blank picture");
}

/// Each form, in the light and in the dark, at the three sizes of the window:
/// the popover is the same, and at 400 sp it has to fit.
#[gtk::test]
fn the_three_forms_in_pictures() {
    for shot in SHOTS {
        for (name, status) in forms() {
            let rig = rig(status);
            resize(&rig.window, shot.width, shot.height);
            rig.open();
            wait_until("the popover", || rig.popover().is_mapped());
            assert!(
                rig.popover().width() <= shot.width,
                "{name} at {}: the popover is {} wide",
                shot.name,
                rig.popover().width()
            );
            for look in [Look::Light, Look::Dark] {
                photograph(&rig, &format!("{name}-{}", shot.name), look);
            }
            Look::Light.apply();
        }
    }
}

/// The states with something typed: a refused Enter, and an address with the
/// menu of the arrow open.
#[gtk::test]
fn the_refused_entry_and_the_menu_in_pictures() {
    let rig = rig(working());
    rig.open();
    rig.type_address("not an address");
    rig.press_enter();
    for look in [Look::Light, Look::Dark] {
        photograph(&rig, "save-refused", look);
    }
    Look::Light.apply();

    rig.type_address("https://example.org/a");
    for look in [Look::Light, Look::Dark] {
        photograph(&rig, "save-typed", look);
    }
    Look::Light.apply();
}

/// The menu of the arrow, with its one item.
#[gtk::test]
fn the_menu_of_the_arrow_in_pictures() {
    let rig = rig(working());
    rig.open();
    rig.type_address("https://example.org/a");
    rig.split().popup();
    let menu = crate::testing::widget_inspection::find_descendant_by_type::<gtk::PopoverMenu>(
        &rig.split(),
    )
    .expect("the menu");
    wait_until("the menu", || menu.is_mapped());
    for look in [Look::Light, Look::Dark] {
        look.apply();
        wait_for_frames(&rig.window, 2);
        wait_for_frames(&menu, 3);
        wait_until("the menu to be drawn", || {
            let paintable = gtk::WidgetPaintable::new(Some(&menu));
            let snapshot = gtk::Snapshot::new();
            paintable.snapshot(&snapshot, f64::from(menu.width()), f64::from(menu.height()));
            snapshot.to_node().is_some()
        });
        let name = format!("save-menu-{}", look.name());
        let picture = picture::save(&menu, &name);
        assert!(picture.colors > 3, "{name}");
    }
    Look::Light.apply();
}
