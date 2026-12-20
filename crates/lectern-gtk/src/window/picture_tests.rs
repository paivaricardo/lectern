// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Pictures of the window and of Main Menu, in `_build/pictures/`, to put
//! beside the approved ones in `design/screenshots/shell/`. They are not in
//! git. A picture that is blank or in the wrong style fails here; what else
//! differs is for the eyes.

use relm4::{adw, gtk};

use super::tests::window_of;
use super::*;
use crate::testing::display::{draw_content, resize, wait_for_frames, wait_until, Look};
use crate::testing::picture::{self, Picture, Shot, MEDIUM, NARROW, SHOTS, WIDE};
use crate::testing::ComponentTester;

fn checked(name: &str, picture: &Picture, look: Look) {
    assert!(picture.path.is_file(), "{name}");
    assert!(picture.colors > 5, "{name}: a blank picture");
    match look {
        Look::Light => assert!(picture.brightness > 0.5, "{name}: {}", picture.brightness),
        Look::Dark => assert!(picture.brightness < 0.5, "{name}: {}", picture.brightness),
    }
}

/// The shell, drawn: the other tests of the window do not draw it.
fn open() -> ComponentTester<Window> {
    let shell = super::tests::open();
    draw_content(&window_of(&shell), true);
    shell
}

#[gtk::test]
fn the_window_wide_medium_and_narrow_in_light_and_dark() {
    let shell = open();
    let window = window_of(&shell);
    for shot in SHOTS {
        for look in [Look::Light, Look::Dark] {
            let name = format!("window-{}-{}", shot.name, look.name());
            let picture = picture::photograph(&window, shot, look, "window");
            checked(&name, &picture, look);
        }
    }
    Look::Light.apply();
}

/// The window at `shot`, with the sections pane or one of the three pages on
/// show, photographed in both styles: `window-<what>-<look>`.
fn photograph_state(
    shell: &ComponentTester<Window>,
    shot: Shot,
    what: &str,
    bring: impl Fn(&ComponentTester<Window>),
) {
    let window = window_of(shell);
    for look in [Look::Light, Look::Dark] {
        resize(&window, shot.width, shot.height);
        look.apply();
        bring(shell);
        wait_for_frames(&window, 3);
        let name = format!("window-{what}-{}", look.name());
        checked(&name, &picture::save(&window, &name), look);
    }
}

#[gtk::test]
fn the_three_pages_of_the_narrow_window() {
    let shell = open();
    for (what, page) in [
        ("narrow-sections", Page::Sections),
        ("narrow-list", Page::List),
        ("narrow-reader", Page::Reader),
    ] {
        photograph_state(&shell, NARROW, what, |shell| {
            shell.send_input(Msg::ShowPage(page));
            shell.process_events();
        });
    }
    Look::Light.apply();
}

#[gtk::test]
fn the_sections_pane_over_the_list_in_the_medium_window() {
    let shell = open();
    let layouts = shell.model().layouts.clone();
    photograph_state(&shell, MEDIUM, "medium-sidebar", |_| {
        layouts.outer_split.set_show_sidebar(true);
    });
    Look::Light.apply();
}

#[gtk::test]
fn main_menu_open_in_light_and_dark_and_the_switcher_on_each_style() {
    let shell = open();
    let window = window_of(&shell);
    resize(&window, WIDE.width, WIDE.height);
    let list = shell.model().list.widget().clone();
    let button = find_menu_button(&list);
    let popover = button.popover().expect("a popover");

    shell.send_input(Msg::Action(Id::MainMenu));
    shell.process_events();
    wait_until("the menu", || popover.is_mapped());
    for (look, style) in [
        (Look::Light, style::Style::System),
        (Look::Dark, style::Style::Dark),
        (Look::Light, style::Style::Light),
    ] {
        look.apply();
        style.apply();
        wait_for_frames(&popover, 3);
        let name = format!("window-menu-{}-{}", style.key(), look.name());
        let picture = picture::save(&popover, &name);
        assert!(picture.colors > 5, "{name}");
    }
    popover.popdown();
    Look::Light.apply();
}

fn find_menu_button(root: &impl IsA<gtk::Widget>) -> gtk::MenuButton {
    crate::testing::widget_inspection::find_all_descendants_by_type::<gtk::MenuButton>(root)
        .into_iter()
        .find(|button| button.icon_name().as_deref() == Some("open-menu-symbolic"))
        .expect("the main menu button")
}

#[gtk::test]
fn the_dialogs_of_the_window_in_the_dark() {
    let shell = open();
    let window = window_of(&shell);
    resize(&window, WIDE.width, WIDE.height);
    Look::Dark.apply();
    shell.send_input(Msg::Action(Id::KeyboardShortcuts));
    shell.process_events();
    wait_for_frames(&window, 3);
    let dialog: adw::Dialog = window.visible_dialog().expect("the dialog");
    let name = "window-shortcuts-dark";
    checked(name, &picture::save(&window, name), Look::Dark);
    dialog.close();
    Look::Light.apply();
}
