// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The sections pane inside the whole window: what the arrows and Enter do to
//! the pane that lies over the list, and the way out of a page that was left
//! before its first drawing.

use lectern_core::library::types::Residence;
use relm4::adw::prelude::*;
use relm4::{adw, gtk};

use super::pictures::{open, open_with};
use super::tests::{folder, sidebar_data};
use super::{Output, View};
use crate::contract::{Area, Page};
use crate::testing::display::{press, resize, wait_for_frames, wait_until};
use crate::testing::widget_inspection::{find_all_descendants_by_type, find_descendant_by_type};
use crate::window::Msg;

/// Runs the main loop until it has nothing to do, and says how many turns that
/// took: a loop that never ends gives the limit.
fn turns_until_idle() -> usize {
    const LIMIT: usize = 3000;
    let context = gtk::glib::MainContext::default();
    let mut turns = 0;
    while turns < LIMIT && context.iteration(false) {
        turns += 1;
    }
    turns
}

/// `AdwSidebar` schedules an idle when it is mapped, to scroll to the row that
/// is selected, and runs it again and again until the viewport has a size.
/// Leaving the page before its first drawing leaves that idle running for
/// ever (libadwaita 1.10, `page_mapped_idle_cb`: it is removed only when the
/// scroll works, when nothing is selected, or when the widget is rebuilt), and
/// the main loop never rests again. The pane keeps no selection while it is
/// not on screen, which ends the idle at its next turn.
#[gtk::test]
fn leaving_the_sections_page_before_it_is_drawn_does_not_leave_the_main_loop_busy() {
    let tester = open(Area::ToRead);
    let window = tester.widget().clone();
    resize(&window, 1024, 768);
    tester.send_input(Msg::Sections(Output::ViewChosen {
        view: View::Archive,
        name: "Archive".to_owned(),
    }));
    tester.send_input(Msg::Sections(Output::Entered));
    resize(&window, 1400, 900);
    turns_until_idle();
    resize(&window, 400, 800);

    // To the sections and straight back, with no frame in between.
    tester.send_input(Msg::ShowPage(Page::Sections));
    tester.send_input(Msg::Sections(Output::Entered));
    let turns = turns_until_idle();

    assert!(turns < 3000, "the main loop is busy for ever");
}

/// The rows are made again when the arrangement changes, and libadwaita scrolls
/// to the selected one as they map: the section on screen must be in sight.
#[gtk::test]
fn the_section_on_screen_is_in_sight_after_the_arrangement_changes() {
    let folders = (1..=40)
        .map(|id| folder(id, &format!("Folder {id}"), Residence::Instapaper, 1))
        .collect();
    let tester = open_with(Area::ToRead, sidebar_data(folders, vec![]));
    let window = tester.widget().clone();
    resize(&window, 1400, 900);
    let sidebar: adw::Sidebar = find_descendant_by_type(&window).expect("the sidebar");
    sidebar.set_selected(37);
    sidebar.emit_by_name::<()>("activated", &[&37_u32]);
    turns_until_idle();

    resize(&window, 400, 768);
    tester.send_input(Msg::ShowPage(Page::Sections));
    wait_for_frames(&window, 3);

    let scrolled: gtk::ScrolledWindow = find_descendant_by_type(&sidebar).expect("it scrolls");
    assert!(
        scrolled.vadjustment().value() > 500.0,
        "Folder 35 is far down, and the page is at {}",
        scrolled.vadjustment().value()
    );
}

// F9 is a real key. The arrows and Enter are what they do to the sidebar (the
// selection moves, and the row is activated), not real keys: a walk with a real
// focus through the pane of a whole window takes Broadway down on a later test
// now and then (`append_node_ops`, "reused_node->consumed"), and the keys
// themselves are proved on the pane alone (`tests.rs`, the arrows and Enter).
// (`build-aux/shard-tests.py` gives a test that brings the display down a
// second try; a window test of this kind makes it do so for a neighbour now
// and then, and the neighbour passes.)
#[gtk::test]
fn at_1024_walking_to_a_folder_leaves_the_pane_open_and_entering_it_closes_it() {
    let tester = open(Area::ToRead);
    let window = tester.widget().clone();
    resize(&window, 1024, 768);
    wait_for_frames(&window, 3);
    let split: adw::OverlaySplitView = find_descendant_by_type(&window).expect("the split view");

    press(gtk::gdk::Key::F9, gtk::gdk::ModifierType::empty());
    wait_until("the pane over the list", || split.shows_sidebar());
    let sidebar: adw::Sidebar = find_descendant_by_type(&window).expect("the sidebar");
    let named = |name: &str| {
        find_all_descendants_by_type::<gtk::Label>(&window)
            .iter()
            .filter(|label| label.text() == name)
            .count()
    };

    // Inbox, Favorites, Archive, and then the first folder.
    for step in 1..=3 {
        sidebar.set_selected(step);
        wait_for_frames(&window, 1);
        assert!(
            split.shows_sidebar(),
            "step {step}: walking does not close it"
        );
    }
    // Its name is on the row and on the header of the list.
    wait_until("the list of the folder", || named("Long Reads") >= 2);

    sidebar.emit_by_name::<()>("activated", &[&3_u32]);
    wait_until("the pane closed", || !split.shows_sidebar());
    // It slides out: let it finish before the window is closed.
    wait_for_frames(&window, 10);
}

/// The measures of the design (`shell.md`, "Breakpoints"): the rows of the
/// sidebar are 38 px apart, those of the page 50 px apart.
#[gtk::test]
fn the_rows_are_as_far_apart_as_the_design_says() {
    let tester = open(Area::ToRead);
    let window = tester.widget().clone();
    let pitch = |window: &gtk::Window| -> f32 {
        let rows = find_all_descendants_by_type::<gtk::ListBoxRow>(window);
        let at = |row: &gtk::ListBoxRow| row.compute_bounds(window).expect("bounds").y();
        at(&rows[1]) - at(&rows[0])
    };
    resize(&window, 1400, 900);
    wait_for_frames(&window, 3);
    assert_eq!(pitch(window.upcast_ref()), 38.0, "in the sidebar");

    resize(&window, 400, 800);
    tester.send_input(Msg::ShowPage(Page::Sections));
    wait_for_frames(&window, 5);
    assert_eq!(pitch(window.upcast_ref()), 50.0, "in the page");
}

/// The names on the switcher are never cut: a longer one, as "Documentos" in
/// Portuguese, makes the pane wider, and the English ones leave it at 296.
#[gtk::test]
fn the_pane_is_as_wide_as_the_longest_name_on_the_switcher_asks() {
    let tester = open(Area::ToRead);
    let window = tester.widget().clone();
    resize(&window, 1400, 900);
    wait_for_frames(&window, 2);
    let switcher = find_all_descendants_by_type::<adw::ViewSwitcher>(&window)
        .into_iter()
        .find(WidgetExt::is_mapped)
        .expect("the switcher");
    let pane = switcher
        .ancestor(adw::ToolbarView::static_type())
        .expect("its pane");
    let cut = || {
        find_all_descendants_by_type::<gtk::Label>(&switcher)
            .into_iter()
            .filter(WidgetExt::is_mapped)
            .filter(|label| label.layout().is_ellipsized())
            .map(|label| label.text().to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(pane.width(), 296);
    assert_eq!(cut(), Vec::<String>::new());

    for label in find_all_descendants_by_type::<gtk::Label>(&switcher) {
        if label.text() == "Documents" {
            label.set_text("Documentos");
        }
    }
    wait_until("the pane to grow", || pane.width() > 296);
    wait_for_frames(&window, 2);
    assert_eq!(cut(), Vec::<String>::new());
    assert!(pane.width() < 340, "{}", pane.width());
}
