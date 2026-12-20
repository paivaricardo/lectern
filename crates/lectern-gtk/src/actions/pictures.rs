// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The pictures of the actions in the whole window, to put beside the approved
//! ones in `design/screenshots/shell/` (`shell-wide-light.png`,
//! `shell-states-light.png`, `shell-menu-dark.png`). They go to
//! `_build/pictures/` and not into git.

use std::time::Duration;

use lectern_core::facade::undo::UndoKind;
use relm4::gtk;
use relm4::gtk::prelude::*;

use crate::contract::{Area, Destination, Notice, OpenItem, INBOX};
use crate::list;
use crate::testing::display::{run_for, start_application, wait_for_frames, wait_until, Look};
use crate::testing::fixture::{sample, Fixture};
use crate::testing::picture::{self, SHOTS};
use crate::testing::widget_inspection::find_all_descendants_by_type;
use crate::testing::ComponentTester;
use crate::window::{Init, Msg, Window};

fn open_window(fixture: Fixture) -> ComponentTester<Window> {
    let core = fixture.core();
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
    wait_until("the window", || window.is_mapped());
    run_for(Duration::from_millis(100));
    shell
}

fn open_item(shell: &ComponentTester<Window>, item: OpenItem) {
    shell.send_input(Msg::List(list::Output::Selected(Some(item))));
    shell.process_events();
    run_for(Duration::from_millis(100));
}

/// The three sizes, light and dark, with `before` run before each picture
/// (a toast times out; a popover closes with the resize).
fn photograph(shell: &ComponentTester<Window>, name: &str, before: impl Fn()) {
    let window = shell.widget().clone();
    for shot in SHOTS {
        for look in [Look::Light, Look::Dark] {
            crate::testing::display::resize(&window, shot.width, shot.height);
            look.apply();
            wait_for_frames(&window, 2);
            before();
            wait_for_frames(&window, 3);
            picture::save(&window, &format!("{name}-{}-{}", shot.name, look.name()));
        }
    }
}

#[gtk::test]
fn the_actions_of_an_open_article_in_pictures() {
    start_application();
    let fixture = Fixture::with_library();
    let plain = fixture.row(sample::PLAIN);
    let finished = fixture.row(sample::ARCHIVED_FAVORITE_ONLY_HERE);
    let shell = open_window(fixture);

    // To Read, not archived, not a favorite: Archive and the empty star.
    open_item(
        &shell,
        OpenItem {
            id: plain.item.id,
            archived: false,
            liked: false,
        },
    );
    photograph(&shell, "actions-open", || ());

    // Archived and a favorite: Move to Inbox and the full star.
    open_item(
        &shell,
        OpenItem {
            id: finished.item.id,
            archived: true,
            liked: true,
        },
    );
    photograph(&shell, "actions-archived", || ());
}

#[gtk::test]
fn the_toast_of_an_archive_and_the_menu_of_more_actions_in_pictures() {
    start_application();
    let fixture = Fixture::with_library();
    let plain = fixture.row(sample::PLAIN);
    let (core, script) = fixture.scripted();
    let undo = script.entry(UndoKind::Move(Destination::Archive));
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
    wait_until("the window", || window.is_mapped());
    open_item(
        &shell,
        OpenItem {
            id: plain.item.id,
            archived: false,
            liked: false,
        },
    );

    // The toast of the key, with its Undo.
    photograph(&shell, "actions-toast", || {
        shell.send_input(Msg::Notice(Notice::with_undo("Article archived", undo)));
        shell.process_events();
    });

    // The menu, open.
    let more = find_all_descendants_by_type::<gtk::MenuButton>(shell.widget())
        .into_iter()
        .find(|button| button.icon_name().as_deref() == Some("view-more-symbolic"))
        .expect("the More Actions button");
    photograph(&shell, "actions-menu", || {
        more.popup();
        shell.process_events();
        run_for(Duration::from_millis(200));
        // A popover is a surface of its own: the window's picture has only
        // the button that opened it, so the menu is photographed by itself.
        let popover = more.popover().expect("the menu");
        let look = if relm4::adw::StyleManager::default().is_dark() {
            "dark"
        } else {
            "light"
        };
        let width = shell.widget().width();
        picture::save(&popover, &format!("actions-menu-popover-{width}-{look}"));
    });
}
