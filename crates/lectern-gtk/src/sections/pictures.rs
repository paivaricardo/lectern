// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The pictures of the sections pane, in the whole window, light and dark, at
//! the three widths, with what the design draws: To Read with its folders and
//! tags, the narrow sections page, the pane over the list, the menus of the two
//! kinds of folder and the page of each later area. They go to
//! `_build/pictures/sections-*.png`, beside the approved ones in
//! `design/screenshots/shell/`; git does not keep them.

use relm4::adw::{self, prelude::*};
use relm4::gtk::{self, glib};

use super::tests::{folder, sidebar_data, tag};
use crate::actions::catalog::Id;
use crate::contract::{Area, Page, INBOX};
use crate::testing::display::{start_application, wait_for_frames, wait_until, Look};
use crate::testing::fixture::Fixture;
use crate::testing::picture::{self, MEDIUM, NARROW, WIDE};
use crate::testing::widget_inspection::find_all_descendants_by_type;
use crate::testing::ComponentTester;
use crate::window::{Init, Msg, Window};
use lectern_core::facade::row::Sidebar;
use lectern_core::facade::state::{Account, Status, Token};
use lectern_core::library::types::Residence;

/// Whether the widget has something to draw yet. A popover is visible and has
/// its size a few frames before that (it fades in), and a picture of it then
/// is `picture.rs`'s "the widget drew nothing": wait for the state, not for a
/// time.
fn draws(widget: &impl IsA<gtk::Widget>) -> bool {
    let paintable = gtk::WidgetPaintable::new(Some(widget));
    let snapshot = gtk::Snapshot::new();
    paintable.snapshot(
        &snapshot,
        f64::from(widget.width()),
        f64::from(widget.height()),
    );
    widget.width() > 0 && snapshot.to_node().is_some()
}

/// The window on a library with an account connected, so that what is only in
/// Lectern wears its cloud.
pub(super) fn open(area: Area) -> ComponentTester<Window> {
    // The library of the approved screenshots: more tags than the five.
    let mut data = sidebar_data(
        vec![
            folder(1, "Long Reads", Residence::Instapaper, 3),
            folder(2, "Programming", Residence::Instapaper, 3),
            folder(3, "Cooking", Residence::Instapaper, 2),
            folder(4, "Someday", Residence::Local, 0),
        ],
        vec![
            tag(1, "history", 4),
            tag(2, "outdoors", 3),
            tag(3, "programming", 3),
            tag(4, "cooking", 2),
            tag(5, "design", 2),
        ],
    );
    (data.inbox, data.favorites, data.archive, data.tags_total) = (12, 5, 5, 17);
    open_with(area, data)
}

/// The same window, on the folders and the tags of `data`.
pub(super) fn open_with(area: Area, data: Sidebar) -> ComponentTester<Window> {
    start_application();
    let fixture = Fixture::with_library();
    let (core, script) = fixture.scripted();
    let last = data.folders.last().expect("a folder").folder.title.clone();
    // As the core does: as many tags as it is asked for.
    script.on.sidebar.answer_with(move |(top, _)| {
        let mut data = data.clone();
        data.tags.truncate(*top);
        Ok(data)
    });
    *script.status.lock().expect("a lock") = Some(Status {
        account: Account::Connected {
            username: None,
            sync: true,
            last_sync: None,
            token: Token::Working,
        },
        ..Status::nothing()
    });
    let tester = ComponentTester::<Window>::launch_keeping(
        Init {
            area,
            view: INBOX,
            core,
            settings: None,
        },
        (fixture, script),
    );
    let window = tester.widget().clone();
    window.present();
    wait_until("the window", || window.is_mapped());
    wait_until("the sidebar", || {
        find_all_descendants_by_type::<gtk::Label>(&window)
            .iter()
            .any(|label| label.text() == last)
    });
    tester
}

fn photograph(tester: &ComponentTester<Window>, shot: picture::Shot, name: &str) {
    for look in [Look::Light, Look::Dark] {
        let picture = picture::photograph(tester.widget(), shot, look, name);
        assert!(picture.colors > 5, "{name}: a blank picture");
    }
    Look::Light.apply();
}

#[gtk::test]
fn the_sections_of_to_read_at_each_width() {
    let tester = open(Area::ToRead);
    photograph(&tester, WIDE, "sections-wide");

    // At 1024 sp the pane is an overlay, opened with Toggle Sidebar.
    for look in [Look::Light, Look::Dark] {
        picture::photograph(tester.widget(), MEDIUM, look, "sections-medium");
        tester.send_input(Msg::Action(Id::ToggleSidebar));
        wait_for_frames(tester.widget(), 3);
        picture::save(
            tester.widget(),
            &format!("sections-medium-sidebar-{}", look.name()),
        );
        tester.send_input(Msg::Action(Id::ToggleSidebar));
        wait_for_frames(tester.widget(), 3);
    }
    Look::Light.apply();
}

#[gtk::test]
fn the_narrow_sections_page() {
    let tester = open(Area::ToRead);
    for look in [Look::Light, Look::Dark] {
        picture::photograph(tester.widget(), NARROW, look, "sections-narrow-list");
        tester.send_input(Msg::ShowPage(Page::Sections));
        wait_for_frames(tester.widget(), 3);
        picture::save(
            tester.widget(),
            &format!("sections-narrow-sections-{}", look.name()),
        );
        tester.send_input(Msg::ShowPage(Page::List));
        wait_for_frames(tester.widget(), 3);
    }
    Look::Light.apply();
}

#[gtk::test]
fn the_menu_of_a_folder_on_instapaper_and_of_one_only_in_lectern() {
    let tester = open(Area::ToRead);
    let window = tester.widget().clone();
    for look in [Look::Light, Look::Dark] {
        picture::photograph(&window, WIDE, look, "sections-wide");
        for (folder, name) in [
            ("Someday", "sections-folder-local"),
            ("Long Reads", "sections-folder-instapaper"),
        ] {
            let row = find_all_descendants_by_type::<gtk::ListBoxRow>(&window)
                .into_iter()
                .find(|row| {
                    find_all_descendants_by_type::<gtk::Label>(row)
                        .iter()
                        .any(|label| label.text() == folder)
                })
                .expect("the row of the folder");
            let press = row
                .observe_controllers()
                .iter::<glib::Object>()
                .filter_map(Result::ok)
                .find_map(|controller| controller.downcast::<gtk::GestureLongPress>().ok())
                .expect("a long press");
            press.emit_by_name::<()>("pressed", &[&10.0_f64, &10.0_f64]);
            wait_for_frames(&window, 3);
            // A popover is a surface of its own: the window's picture does not
            // hold it, so it is photographed by itself.
            let open_popover = || {
                find_all_descendants_by_type::<gtk::PopoverMenu>(&window)
                    .into_iter()
                    .find(|popover| popover.is_visible() && draws(popover))
            };
            wait_until("the menu to be drawn", || open_popover().is_some());
            let popover = open_popover().expect("the menu is open");
            wait_for_frames(&popover, 2);
            picture::save(&popover, &format!("{name}-{}", look.name()));
            popover.popdown();
            wait_for_frames(&window, 2);
        }
    }
    Look::Light.apply();
}

#[gtk::test]
fn the_page_of_each_later_area() {
    for (id, name) in [
        (Id::AreaDiscover, "discover"),
        (Id::AreaDocuments, "documents"),
        (Id::AreaBooks, "books"),
    ] {
        let tester = open(Area::ToRead);
        let window = tester.widget().clone();
        tester.send_input(Msg::Action(id));
        wait_for_frames(&window, 3);
        for look in [Look::Light, Look::Dark] {
            picture::photograph(&window, WIDE, look, &format!("sections-{name}"));
        }
    }
    Look::Light.apply();
}

/// The tags of the mockup, the most used first.
const MOCKUP_TAGS: [(&str, u32); 18] = [
    ("history", 4),
    ("design", 3),
    ("outdoors", 3),
    ("programming", 3),
    ("cooking", 2),
    ("learning", 2),
    ("rust", 2),
    ("science", 2),
    ("typography", 2),
    ("books", 1),
    ("culture", 1),
    ("gnome", 1),
    ("linux", 1),
    ("music", 1),
    ("photography", 1),
    ("software", 1),
    ("web", 1),
    ("writing", 1),
];

#[gtk::test]
fn the_section_of_the_tags_open_with_all_of_them() {
    let mut data = sidebar_data(
        vec![
            folder(1, "Long Reads", Residence::Instapaper, 3),
            folder(2, "Programming", Residence::Instapaper, 3),
            folder(3, "Cooking", Residence::Instapaper, 2),
            folder(4, "Someday", Residence::Local, 0),
        ],
        (1..)
            .zip(MOCKUP_TAGS)
            .map(|(id, (name, items))| tag(id, name, items))
            .collect(),
    );
    (data.inbox, data.favorites, data.archive) = (12, 5, 5);
    let tester = open_with(Area::ToRead, data);
    let window = tester.widget().clone();
    let sidebar: adw::Sidebar =
        crate::testing::widget_inspection::find_descendant_by_type(&window).expect("the sidebar");
    let at = (0..)
        .map_while(|at| sidebar.item(at))
        .position(|item| {
            item.title()
                .is_some_and(|title| title.starts_with("Show All"))
        })
        .expect("the row that opens the tags");
    sidebar.emit_by_name::<()>("activated", &[&u32::try_from(at).expect("small")]);
    wait_until("all the tags", || {
        find_all_descendants_by_type::<gtk::Label>(&window)
            .iter()
            .any(|label| label.text() == "writing")
    });
    photograph(&tester, WIDE, "sections-tags-open");
}
