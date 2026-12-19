// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The tests of the glue of the example screen: it subscribes, loads, pages,
//! commands, listens to the event of the command and tells its error. The
//! rules of what the list holds are tested in `core::listing`, with no display.

use std::sync::Arc;

use lectern_core::facade::events::Articles;
use lectern_core::facade::input::Destination;
use lectern_core::facade::undo::UndoKind;
use relm4::gtk;
use relm4::gtk::prelude::*;

use super::*;
use crate::contract::{Button, INBOX};
use crate::testing::display::{start_application, wait_until};
use crate::testing::fixture::{Fixture, Notices};
use crate::testing::scripted::Script;
use crate::testing::widget_inspection::find_descendant_by_type;
use crate::testing::ComponentTester;

/// The example on a scripted door, with the toasts it said and what it asked.
fn open(fixture: Fixture) -> (ComponentTester<Example>, Notices, Arc<Script>, gtk::ListBox) {
    start_application();
    let (core, script) = fixture.scripted();
    open_on(fixture, core, script)
}

fn open_on(
    fixture: Fixture,
    core: lectern_core::facade::AppCore,
    script: Arc<Script>,
) -> (ComponentTester<Example>, Notices, Arc<Script>, gtk::ListBox) {
    let (toasts, notices) = Notices::collect();
    let tester = ComponentTester::<Example>::launch_keeping(
        Init {
            services: Services { core, toasts },
            view: INBOX,
        },
        fixture,
    );
    let list = find_descendant_by_type::<gtk::ListBox>(tester.widget()).expect("the list");
    (tester, notices, script, list)
}

fn count(list: &gtk::ListBox) -> u32 {
    list.observe_children().n_items()
}

fn title(list: &gtk::ListBox, at: i32) -> String {
    let row = list.row_at_index(at).expect("that row");
    let label = row.child().and_downcast::<gtk::Label>().expect("a label");
    label.text().to_string()
}

#[gtk::test]
fn it_subscribes_and_the_first_event_loads_the_first_rows_newest_first() {
    let (tester, notices, _script, list) = open(Fixture::with_articles(5));

    wait_until("the five rows", || count(&list) == 5);

    assert_eq!(title(&list, 0), "Article 5");
    assert_eq!(title(&list, 4), "Article 1");
    assert_eq!(notices.all(), [], "a load that works says nothing");
    drop(tester);
}

#[gtk::test]
fn page_two_follows_page_one_and_stops_at_the_end() {
    let (tester, _notices, _script, list) = open(Fixture::with_articles(120));
    wait_until("page 1", || count(&list) == 50);
    assert_eq!(title(&list, 49), "Article 71");

    tester.send_input(Input::More);
    wait_until("page 2", || count(&list) == 100);
    assert_eq!(title(&list, 50), "Article 70", "no row twice");

    tester.send_input(Input::More);
    wait_until("page 3", || count(&list) == 120);
    tester.send_input(Input::More);
    tester.process_events();
    assert_eq!(count(&list), 120, "the list is whole");
}

#[gtk::test]
fn a_command_waits_for_its_event_and_its_toast_has_an_undo_that_can_be_done() {
    let fixture = Fixture::with_articles(5);
    let (tester, notices, script, list) = open(fixture);
    wait_until("the five rows", || count(&list) == 5);

    // The person chooses the first row and archives it.
    list.select_row(list.row_at_index(0).as_ref());
    tester.process_events();
    tester.send_input(Input::Archive);
    notices.wait_for(1);

    // 4. The command went to the core, and the row did not leave yet.
    assert_eq!(
        *script.moved.lock().expect("a lock"),
        [(ItemId(5), Destination::Archive)]
    );
    assert_eq!(count(&list), 5, "the row leaves with the event, not before");
    // 6. The toast carries the undo, and the core says that it can be done.
    let notice = &notices.all()[0];
    assert_eq!(notice.text, "Article archived");
    let Some(Button::Undo(undo)) = notice.button.clone() else {
        panic!("the toast has an Undo: {notice:?}");
    };
    assert!(tester.model().services.core.can_undo(undo));
    assert!(script
        .undoable
        .lock()
        .expect("a lock")
        .contains(&(undo, UndoKind::Move(Destination::Archive))));

    // 5. The event: the row is asked for again, and it no longer belongs, since
    // the core now has it archived.
    script.world.lock().expect("a lock")[0].item.archived = true;
    tester.send_input(Input::Core(Event::Articles(Articles::Changed {
        items: vec![ItemId(5)],
    })));
    wait_until("the row to leave", || count(&list) == 4);
    assert_eq!(title(&list, 0), "Article 4");
}

#[gtk::test]
fn a_failed_command_is_a_toast_with_the_sentence_of_the_error() {
    let fixture = Fixture::with_articles(2);
    let (core, script) = fixture.scripted();
    *script.moves_fail.lock().expect("a lock") = Some(FacadeError::Offline);
    let (tester, notices, _script, list) = open_on(fixture, core, script);
    wait_until("the rows", || count(&list) == 2);

    list.select_row(list.row_at_index(0).as_ref());
    tester.process_events();
    tester.send_input(Input::Archive);
    notices.wait_for(1);

    assert_eq!(
        notices.all(),
        [Notice::plain(words::sentence(&FacadeError::Offline))]
    );
}

#[gtk::test]
fn a_failed_reload_is_shown_in_a_line_and_a_toast_and_the_rows_stay() {
    let fixture = Fixture::with_articles(3);
    let (core, script) = fixture.scripted();
    let (tester, notices, script, list) = open_on(fixture, core, script);
    wait_until("the rows", || count(&list) == 3);

    // The next reload fails.
    *script.list.lock().expect("a lock") = Some(Box::new(|_, _, _| Err(FacadeError::Offline)));
    tester.send_input(Input::Core(Event::Reload));
    notices.wait_for(1);

    let sentence = words::sentence(&FacadeError::Offline);
    assert_eq!(notices.all(), [Notice::plain(sentence.clone())]);
    assert_eq!(tester.model().failure.as_deref(), Some(sentence.as_str()));
    assert_eq!(count(&list), 3, "a failure does not empty the list");

    // And it works again: the line goes.
    *script.list.lock().expect("a lock") = None;
    tester.send_input(Input::Core(Event::Reload));
    wait_until("the line to go", || tester.model().failure.is_none());
}
