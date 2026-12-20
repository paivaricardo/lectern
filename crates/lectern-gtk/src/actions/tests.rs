// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The actions of an article against a core: each key, its toast and its Undo,
//! the order of two keys, an answer that comes late, the address buttons and
//! the browser. The states and the orders are in `plans/TAR-069.md`; the rules
//! of the order are proved with no widget in `flow`.

use std::sync::Arc;

use lectern_core::facade::input::Destination;
use lectern_core::facade::row::Row;
use lectern_core::facade::undo::{UndoId, UndoKind};
use lectern_core::facade::{AppCore, FacadeError};
use lectern_core::library::LibraryError;
use relm4::gtk;
use relm4::gtk::prelude::*;

use super::*;
use crate::contract::{Button, INBOX};
use crate::testing::display::{start_application, wait_until};
use crate::window::browser::seam;
use relm4::gtk::{gio, glib};

/// What went to the launcher of the window's browser module.
fn launched() -> Vec<String> {
    seam::launched()
}
use crate::testing::fixture::{sample, Fixture, Notices};
use crate::testing::scripted::Script;
use crate::testing::ComponentTester;

/// The screen on a core, with what it said and what it told.
struct Shown {
    tester: ComponentTester<ItemActions>,
    notices: Notices,
    core: AppCore,
    /// What the screen told the window, kept as it comes.
    told: std::cell::RefCell<Vec<Told>>,
}

/// What the screen's `Output` said, in a form that can be compared.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Told {
    Left(ItemId),
    Enabled(Id, bool),
    Liked(UndoId),
    Undo,
}

impl Shown {
    fn send(&self, input: Input) {
        self.tester.send_input(input);
    }

    /// The article is open, as the list would say it.
    fn open(&self, row: &Row) {
        self.send(Input::Item(Some(open_of(row))));
    }

    fn press(&self, id: Id) {
        self.send(Input::Action(id));
    }

    /// Everything the screen told the window so far.
    fn told(&self) -> Vec<Told> {
        self.tester.process_events();
        while let Some(output) = self.tester.try_recv_output() {
            self.told.borrow_mut().push(match output {
                Output::Left(item) => Told::Left(item),
                Output::Enabled(id, on) => Told::Enabled(id, on),
                Output::Liked(undo) => Told::Liked(undo),
                Output::Undo => Told::Undo,
            });
        }
        self.told.borrow().clone()
    }

    /// The tells that are about the article leaving.
    fn left(&self) -> Vec<ItemId> {
        self.told()
            .into_iter()
            .filter_map(|told| match told {
                Told::Left(item) => Some(item),
                Told::Enabled(..) | Told::Liked(_) | Told::Undo => None,
            })
            .collect()
    }

    /// The last thing said about whether `id` can be done.
    fn enabled(&self, id: Id) -> Option<bool> {
        self.told().into_iter().rev().find_map(|told| match told {
            Told::Enabled(said, on) if said == id => Some(on),
            _ => None,
        })
    }

    fn said(&self) -> Vec<Notice> {
        self.tester.process_events();
        self.notices.all()
    }

    fn texts(&self) -> Vec<String> {
        self.said().into_iter().map(|notice| notice.text).collect()
    }

    fn row(&self, fixture: &Fixture, item: ItemId) -> Row {
        fixture.run(self.core.item(item)).expect("the article")
    }
}

fn open_of(row: &Row) -> OpenItem {
    OpenItem {
        id: row.item.id,
        archived: row.item.archived,
        liked: row.item.liked,
    }
}

/// The screen on the real core of `fixture`, in `view`.
fn show(fixture: &Fixture, view: View) -> Shown {
    start_application();
    on_core(fixture, fixture.core(), view)
}

fn on_core(fixture: &Fixture, core: AppCore, view: View) -> Shown {
    let (toasts, notices) = Notices::collect();
    let tester = ComponentTester::<ItemActions>::launch_keeping(
        Init {
            services: Services {
                core: core.clone(),
                toasts,
            },
        },
        // The runtime of the core lives as long as the screen does.
        fixture.core(),
    );
    tester.send_input(Input::Showing {
        view,
        searching: false,
    });
    Shown {
        tester,
        notices,
        core,
        told: std::cell::RefCell::default(),
    }
}

/// The screen on a scripted door.
fn scripted(fixture: &Fixture, view: View) -> (Shown, Arc<Script>) {
    start_application();
    let (core, script) = fixture.scripted();
    (on_core(fixture, core, view), script)
}

fn undo_of(notice: &Notice) -> UndoId {
    match notice.button {
        Some(Button::Undo(undo)) => undo,
        ref other => panic!("an Undo was expected, got {other:?}"),
    }
}

// --- Archive and Move to Inbox -------------------------------------------------

#[gtk::test]
fn archive_moves_the_open_article_says_so_with_its_undo_and_tells_the_list() {
    let fixture = Fixture::with_library();
    let plain = fixture.row(sample::PLAIN);
    let shown = show(&fixture, INBOX);
    shown.open(&plain);

    shown.press(Id::Archive);

    wait_until("the toast", || !shown.said().is_empty());
    let notices = shown.said();
    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0].text, "Article archived");
    assert!(
        shown.core.can_undo(undo_of(&notices[0])),
        "the core has the entry"
    );
    assert_eq!(
        shown.core.last_undo(),
        Some(UndoKind::Move(Destination::Archive))
    );
    wait_until("the list to be told", || !shown.left().is_empty());
    assert_eq!(shown.left(), [plain.item.id]);
    assert!(shown.row(&fixture, plain.item.id).item.archived);
}

#[gtk::test]
fn on_an_archived_article_the_same_key_moves_it_to_inbox() {
    let fixture = Fixture::with_library();
    let kept = fixture.row(sample::NOT_DOWNLOADED);
    assert!(kept.item.archived);
    let shown = show(&fixture, View::Archive);
    shown.open(&kept);

    shown.press(Id::Archive);

    wait_until("the toast", || !shown.said().is_empty());
    assert_eq!(shown.texts(), ["Article moved to Inbox"]);
    wait_until("the list to be told", || !shown.left().is_empty());
    let row = shown.row(&fixture, kept.item.id);
    assert!(!row.item.archived);
}

#[gtk::test]
fn an_archived_article_in_a_folder_leaves_the_folder_with_the_archive() {
    let fixture = Fixture::with_library();
    let in_work = fixture.row(sample::IN_THE_WORK_FOLDER);
    let work = fixture.folder(sample::WORK);
    let shown = show(&fixture, View::Folder(work.id));
    shown.open(&in_work);

    shown.press(Id::Archive);

    wait_until("the list to be told", || !shown.left().is_empty());
    assert_eq!(shown.left(), [in_work.item.id]);
}

#[gtk::test]
fn in_favorites_an_archived_article_stays_in_the_list_and_nothing_is_told() {
    let fixture = Fixture::with_library();
    let favorite = fixture.row(sample::FAVORITE_ON_THE_WAY);
    let shown = show(&fixture, View::Liked);
    shown.open(&favorite);

    shown.press(Id::Archive);

    wait_until("the toast", || !shown.said().is_empty());
    // The row is read again before the screen decides: let it finish.
    wait_until("the core to have it archived", || {
        shown.tester.process_events();
        shown.row(&fixture, favorite.item.id).item.archived
    });
    shown.tester.process_events();
    assert_eq!(shown.left(), []);
    // It is still the open article, and A is Move to Inbox now.
    shown.press(Id::Archive);
    wait_until("the second toast", || shown.said().len() == 2);
    assert_eq!(shown.texts()[1], "Article moved to Inbox");
}

/// Archives the plain article in `view` and says whether the list was told
/// that it left.
fn archive_in(view: impl FnOnce(&Fixture) -> View, searching: bool) -> Vec<ItemId> {
    let fixture = Fixture::with_library();
    let plain = fixture.row(sample::PLAIN);
    let view = view(&fixture);
    let shown = show(&fixture, view);
    shown.send(Input::Showing { view, searching });
    shown.open(&plain);

    shown.press(Id::Archive);

    wait_until("the toast", || !shown.said().is_empty());
    wait_until("the core to have it", || {
        shown.tester.process_events();
        shown.row(&fixture, plain.item.id).item.archived
    });
    crate::testing::display::settle();
    shown.left()
}

#[gtk::test]
fn in_a_tag_an_archived_article_stays() {
    let told = archive_in(|fixture| View::Tag(fixture.tag(sample::ESSAYS).id), false);
    assert_eq!(told, []);
}

#[gtk::test]
fn in_a_search_an_archived_article_stays() {
    assert_eq!(archive_in(|_| INBOX, true), []);
}

// --- Favorite --------------------------------------------------------------------

#[gtk::test]
fn a_favorite_is_on_the_undo_list_says_nothing_and_stays_in_inbox() {
    let fixture = Fixture::with_library();
    let plain = fixture.row(sample::PLAIN);
    let shown = show(&fixture, INBOX);
    shown.open(&plain);

    shown.press(Id::Favorite);

    wait_until("the core to have it", || {
        shown.tester.process_events();
        shown.row(&fixture, plain.item.id).item.liked
    });
    assert_eq!(shown.core.last_undo(), Some(UndoKind::Like(true)));
    shown.tester.process_events();
    assert_eq!(shown.said(), [], "the star is the answer");
    assert_eq!(shown.left(), []);
    // No toast carries the entry, so the window is told of it.
    let liked = || -> Vec<UndoId> {
        shown
            .told()
            .into_iter()
            .filter_map(|told| match told {
                Told::Liked(undo) => Some(undo),
                _ => None,
            })
            .collect()
    };
    wait_until("the window to be told", || !liked().is_empty());
    let liked = liked();
    assert_eq!(liked.len(), 1, "told once");
    assert!(shown.core.can_undo(liked[0]), "the entry is the core's");
}

#[gtk::test]
fn taking_a_favorite_out_in_favorites_tells_the_list_that_it_left() {
    let fixture = Fixture::with_library();
    let favorite = fixture.row(sample::FAVORITE_ON_THE_WAY);
    let shown = show(&fixture, View::Liked);
    shown.open(&favorite);

    shown.press(Id::Favorite);

    wait_until("the list to be told", || !shown.left().is_empty());
    assert_eq!(shown.left(), [favorite.item.id]);
    assert_eq!(shown.said(), []);
    assert!(!shown.row(&fixture, favorite.item.id).item.liked);
}

#[gtk::test]
fn the_buttons_follow_what_the_list_says_of_the_open_article() {
    let fixture = Fixture::with_library();
    let favorite = fixture.row(sample::FAVORITE_ON_THE_WAY);
    let shown = show(&fixture, INBOX);

    shown.open(&favorite);
    shown.tester.process_events();
    assert!(shown.tester.model().liked());
    assert!(!shown.tester.model().archived());

    // The phone archived it and took the star off: the list says so.
    shown.send(Input::Item(Some(OpenItem {
        id: favorite.item.id,
        archived: true,
        liked: false,
    })));
    shown.tester.process_events();
    assert!(!shown.tester.model().liked());
    assert!(shown.tester.model().archived());
}

#[gtk::test]
fn a_message_that_changes_nothing_does_not_set_the_icon_of_a_button_again() {
    let fixture = Fixture::with_library();
    let plain = fixture.row(sample::PLAIN);
    let shown = show(&fixture, INBOX);
    shown.open(&plain);
    shown.tester.process_events();
    let buttons = crate::testing::widget_inspection::find_all_descendants_by_type::<gtk::Button>(
        shown.tester.widget(),
    );
    assert!(buttons.len() >= 2, "the two buttons of the header");
    let notified = std::rc::Rc::new(std::cell::Cell::new(0));
    for button in &buttons {
        let count = std::rc::Rc::clone(&notified);
        button.connect_icon_name_notify(move |_| count.set(count.get() + 1));
    }

    // GTK draws an icon again each time it is set, even with the same name,
    // and the Broadway server of the tests does not survive that at every
    // message (found with the real window, TAR-069).
    shown.send(Input::Showing {
        view: INBOX,
        searching: false,
    });
    shown.open(&plain);
    shown.tester.process_events();
    assert_eq!(notified.get(), 0);

    // What changes is set.
    shown.send(Input::Item(Some(OpenItem {
        id: plain.item.id,
        archived: true,
        liked: true,
    })));
    shown.tester.process_events();
    assert_eq!(notified.get(), 2, "the two icons changed");
}

// --- Delete ----------------------------------------------------------------------

#[gtk::test]
fn delete_says_so_with_its_undo_tells_the_list_and_the_article_is_gone() {
    let fixture = Fixture::with_library();
    let plain = fixture.row(sample::PLAIN);
    let shown = show(&fixture, INBOX);
    shown.open(&plain);

    shown.press(Id::Delete);

    wait_until("the toast", || !shown.said().is_empty());
    let notices = shown.said();
    assert_eq!(notices[0].text, "Article deleted");
    assert!(shown.core.can_undo(undo_of(&notices[0])));
    assert_eq!(shown.core.last_undo(), Some(UndoKind::Delete));
    wait_until("the list to be told", || !shown.left().is_empty());
    assert_eq!(shown.left(), [plain.item.id]);
    let gone = fixture.run(shown.core.item(plain.item.id));
    assert_eq!(
        gone.err(),
        Some(FacadeError::Library(LibraryError::NotFound))
    );
}

#[gtk::test]
fn delete_asks_nothing_first_and_leaves_even_where_the_row_would_stay() {
    let fixture = Fixture::with_library();
    let favorite = fixture.row(sample::FAVORITE_ON_THE_WAY);
    let shown = show(&fixture, View::Liked);
    shown.send(Input::Showing {
        view: View::Liked,
        searching: true,
    });
    shown.open(&favorite);

    shown.press(Id::Delete);

    wait_until("the list to be told", || !shown.left().is_empty());
    assert_eq!(shown.texts(), ["Article deleted"]);
}

// --- What the core refuses, and what it does not change ----------------------------

#[gtk::test]
fn a_refused_command_says_why_with_the_words_of_the_core_and_changes_nothing() {
    let fixture = Fixture::with_library();
    let plain = fixture.row(sample::PLAIN);
    let (shown, script) = scripted(&fixture, INBOX);
    script.on.move_to.fail(FacadeError::Closed);
    shown.open(&plain);

    shown.press(Id::Archive);

    wait_until("the toast", || !shown.said().is_empty());
    let said = shown.said();
    assert_eq!(
        said[0].text,
        crate::core::words::sentence(&FacadeError::Closed)
    );
    assert_eq!(said[0].button, None);
    assert_eq!(shown.left(), []);
}

#[gtk::test]
fn a_command_that_changed_nothing_says_nothing_and_tells_the_list_nothing() {
    let fixture = Fixture::with_library();
    let plain = fixture.row(sample::PLAIN);
    let (shown, script) = scripted(&fixture, INBOX);
    script.on.move_to.answer(None);
    shown.open(&plain);

    shown.press(Id::Archive);

    wait_until("the question", || script.on.move_to.times() == 1);
    shown.tester.process_events();
    crate::testing::display::settle();
    assert_eq!(shown.said(), []);
    assert_eq!(shown.left(), []);
}

// --- The order of two keys ------------------------------------------------------------

/// Two articles of the library, the first the one open, the second the next.
fn two(fixture: &Fixture) -> (Row, Row) {
    (
        fixture.row(sample::PLAIN),
        fixture.row(sample::NO_TEXT_TO_SHOW),
    )
}

/// What the scripted core would answer after `item` was archived.
fn archived_in_the_world(script: &Script, item: ItemId) {
    let mut world = script.world.lock().expect("a lock");
    let row = world
        .iter_mut()
        .find(|row| row.item.id == item)
        .expect("a row");
    row.item.archived = true;
}

#[gtk::test]
fn a_second_key_before_the_first_answer_acts_on_the_next_article_and_never_twice_on_the_first() {
    let fixture = Fixture::with_library();
    let (first, next) = two(&fixture);
    let (shown, script) = scripted(&fixture, INBOX);
    let gate = script.on.move_to.hold();
    shown.open(&first);

    shown.press(Id::Archive);
    shown.press(Id::Archive);
    wait_until("the first question", || gate.arrived() == 1);
    shown.tester.process_events();
    assert_eq!(script.on.move_to.times(), 1, "the second key waits");

    // The first is answered; the list moves on to the next article.
    archived_in_the_world(&script, first.item.id);
    let undo = script.entry(UndoKind::Move(Destination::Archive));
    assert!(gate.answer(Some(undo)));
    wait_until("the list to be told", || !shown.left().is_empty());
    assert_eq!(shown.left(), [first.item.id]);
    // The list says the first is still the open one: nothing is asked of it.
    shown.open(&archived_row(&first));
    shown.tester.process_events();
    assert_eq!(script.on.move_to.times(), 1);

    shown.open(&next);
    wait_until("the second question", || script.on.move_to.times() == 2);
    assert_eq!(
        script.on.move_to.asked(),
        [
            (first.item.id, Destination::Archive),
            (next.item.id, Destination::Archive)
        ]
    );
}

fn archived_row(row: &Row) -> Row {
    let mut row = row.clone();
    row.item.archived = true;
    row
}

#[gtk::test]
fn a_key_that_waited_too_long_is_dropped_and_falls_on_no_article() {
    let fixture = Fixture::with_library();
    let (first, next) = two(&fixture);
    let (shown, script) = scripted(&fixture, INBOX);
    let gate = script.on.move_to.hold();
    shown.open(&first);
    shown.press(Id::Archive);
    shown.press(Id::Archive);
    wait_until("the first question", || gate.arrived() == 1);

    // Nobody answers for a long time: the second key goes.
    shown.send(Input::Stale(1));
    archived_in_the_world(&script, first.item.id);
    let undo = script.entry(UndoKind::Move(Destination::Archive));
    assert!(gate.answer(Some(undo)));
    wait_until("the list to be told", || !shown.left().is_empty());
    shown.open(&next);
    shown.tester.process_events();
    crate::testing::display::settle();

    assert_eq!(
        script.on.move_to.times(),
        1,
        "the old key did not come back"
    );
}

#[gtk::test]
fn a_key_that_nobody_released_goes_by_its_own_timer() {
    let fixture = Fixture::with_library();
    let (first, next) = two(&fixture);
    let (shown, script) = scripted(&fixture, INBOX);
    let gate = script.on.move_to.hold();
    shown.open(&first);
    shown.press(Id::Archive);
    shown.press(Id::Archive);
    wait_until("the first question", || gate.arrived() == 1);
    assert_eq!(shown.tester.model().flow.waiting(), 1);

    wait_until("the key to go", || {
        shown.tester.process_events();
        shown.tester.model().flow.waiting() == 0
    });

    // What came late does not fall on the next article.
    archived_in_the_world(&script, first.item.id);
    let undo = script.entry(UndoKind::Move(Destination::Archive));
    assert!(gate.answer(Some(undo)));
    wait_until("the list to be told", || !shown.left().is_empty());
    shown.open(&next);
    shown.tester.process_events();
    crate::testing::display::settle();
    assert_eq!(script.on.move_to.times(), 1);
}

#[gtk::test]
fn an_answer_that_comes_after_the_selection_moved_says_it_and_touches_the_new_selection_not() {
    let fixture = Fixture::with_library();
    let (first, next) = two(&fixture);
    let (shown, script) = scripted(&fixture, INBOX);
    let gate = script.on.move_to.hold();
    shown.open(&first);
    shown.press(Id::Archive);
    wait_until("the question", || gate.arrived() == 1);

    // The person chose another article before the answer came.
    shown.open(&next);
    archived_in_the_world(&script, first.item.id);
    let undo = script.entry(UndoKind::Move(Destination::Archive));
    assert!(gate.answer(Some(undo)));

    wait_until("the toast", || !shown.said().is_empty());
    assert_eq!(shown.texts(), ["Article archived"]);
    shown.tester.process_events();
    crate::testing::display::settle();
    assert_eq!(shown.left(), [], "the open article did not leave");
    // And the next one answers to its own key.
    gate.open();
    shown.press(Id::Archive);
    wait_until("the next question", || script.on.move_to.times() == 2);
    assert_eq!(
        script.on.move_to.last_asked().map(|ask| ask.0),
        Some(next.item.id)
    );
}

#[gtk::test]
fn a_sync_that_archived_it_first_leaves_the_key_a_no_op_with_nothing_said() {
    let fixture = Fixture::with_library();
    let plain = fixture.row(sample::PLAIN);
    let (shown, script) = scripted(&fixture, INBOX);
    // The core finds it archived already, as a pull of the phone's change would.
    script.on.move_to.answer(None);
    shown.open(&plain);

    shown.press(Id::Archive);
    wait_until("the question", || script.on.move_to.times() == 1);
    crate::testing::display::settle();

    assert_eq!(shown.said(), []);
    // The update of the list comes: now it is archived and A is Move to Inbox.
    shown.open(&archived_row(&plain));
    script.on.move_to.unscript();
    shown.press(Id::Archive);
    wait_until("the second question", || script.on.move_to.times() == 2);
    assert_eq!(
        script.on.move_to.last_asked(),
        Some((plain.item.id, Destination::Inbox))
    );
}

#[gtk::test]
fn a_second_delete_before_the_answer_is_dropped_and_so_is_one_on_the_article_that_left() {
    let fixture = Fixture::with_library();
    let (first, next) = two(&fixture);
    let (shown, script) = scripted(&fixture, INBOX);
    let gate = script.on.delete.hold();
    shown.open(&first);

    shown.press(Id::Delete);
    shown.press(Id::Delete);
    wait_until("the question", || gate.arrived() == 1);
    shown.tester.process_events();
    assert_eq!(script.on.delete.times(), 1);

    let undo = script.entry(UndoKind::Delete);
    assert!(gate.answer(undo));
    wait_until("the list to be told", || !shown.left().is_empty());
    // The deleted one is still the open article for a moment.
    shown.press(Id::Delete);
    shown.tester.process_events();
    crate::testing::display::settle();
    assert_eq!(script.on.delete.times(), 1, "nothing is deleted unseen");

    // Once the next article is open, a press is for it.
    gate.open();
    shown.open(&next);
    shown.press(Id::Delete);
    wait_until("the second question", || script.on.delete.times() == 2);
    assert_eq!(script.on.delete.asked(), [first.item.id, next.item.id]);
}

// --- Open in Browser, Copy Link --------------------------------------------------------

#[gtk::test]
fn the_address_buttons_are_off_for_an_article_without_an_address_and_on_for_the_others() {
    let fixture = Fixture::with_library();
    let document = fixture.row(sample::DOCUMENT);
    let plain = fixture.row(sample::PLAIN);
    let shown = show(&fixture, INBOX);

    shown.open(&document);
    wait_until("the answer", || shown.enabled(Id::OpenInBrowser).is_some());
    assert_eq!(shown.enabled(Id::OpenInBrowser), Some(false));
    assert_eq!(shown.enabled(Id::CopyLink), Some(false));

    shown.open(&plain);
    wait_until("the answer", || {
        shown.enabled(Id::OpenInBrowser) == Some(true)
    });
    assert_eq!(shown.enabled(Id::CopyLink), Some(true));
}

#[gtk::test]
fn what_is_known_of_the_address_of_an_article_that_is_no_longer_open_is_dropped() {
    let fixture = Fixture::with_library();
    let document = fixture.row(sample::DOCUMENT);
    let plain = fixture.row(sample::PLAIN);
    let (shown, script) = scripted(&fixture, INBOX);
    let gate = script.on.item.hold();

    // The first article opens, then the second one before the first's answer.
    shown.open(&plain);
    shown.open(&document);
    wait_until("both questions", || gate.arrived() == 2);
    assert!(gate.answer(plain.clone()), "the old one answers first");
    shown.tester.process_events();
    crate::testing::display::settle();
    assert_eq!(shown.enabled(Id::OpenInBrowser), None, "dropped");

    assert!(gate.answer(document.clone()));
    wait_until("the right answer", || {
        shown.enabled(Id::OpenInBrowser).is_some()
    });
    assert_eq!(shown.enabled(Id::OpenInBrowser), Some(false));
}

#[gtk::test]
fn open_in_browser_opens_the_address_of_the_article() {
    let fixture = Fixture::with_library();
    let plain = fixture.row(sample::PLAIN);
    let shown = show(&fixture, INBOX);
    shown.open(&plain);

    shown.press(Id::OpenInBrowser);

    wait_until("the browser", || !launched().is_empty());
    assert_eq!(launched(), ["https://slowriver.example.org/patience"]);
    assert_eq!(shown.said(), [], "the browser is the answer");
}

#[gtk::test]
fn an_address_that_is_not_a_web_one_is_not_opened_and_the_person_is_told() {
    let fixture = Fixture::with_library();
    let plain = fixture.row(sample::PLAIN);
    let (shown, script) = scripted(&fixture, INBOX);
    script
        .world
        .lock()
        .expect("a lock")
        .iter_mut()
        .find(|row| row.item.id == plain.item.id)
        .expect("a row")
        .item
        .url = Some("file:///etc/passwd".to_owned());
    let before = launched().len();
    shown.open(&plain);

    shown.press(Id::OpenInBrowser);

    wait_until("the toast", || !shown.said().is_empty());
    assert_eq!(shown.texts(), ["Lectern could not open the browser."]);
    assert_eq!(launched().len(), before, "nothing went to the launcher");
}

#[gtk::test]
fn a_browser_that_does_not_open_says_so() {
    let fixture = Fixture::with_library();
    let plain = fixture.row(sample::PLAIN);
    let shown = show(&fixture, INBOX);
    seam::answer_with(Err(glib::Error::new(
        gio::IOErrorEnum::NotSupported,
        "no browser",
    )));
    shown.open(&plain);

    shown.press(Id::OpenInBrowser);

    wait_until("the toast", || !shown.said().is_empty());
    seam::answer_with(Ok(()));
    assert_eq!(shown.texts(), ["Lectern could not open the browser."]);
}

#[gtk::test]
fn a_key_for_an_article_with_no_address_says_so_instead_of_doing_nothing() {
    let fixture = Fixture::with_library();
    let document = fixture.row(sample::DOCUMENT);
    let shown = show(&fixture, INBOX);
    shown.open(&document);

    shown.press(Id::CopyLink);

    wait_until("the toast", || !shown.said().is_empty());
    assert_eq!(shown.texts(), ["This article has no web address"]);
}

#[gtk::test]
fn copy_link_puts_the_address_on_the_clipboard_and_says_so() {
    let fixture = Fixture::with_library();
    let plain = fixture.row(sample::PLAIN);
    let shown = show(&fixture, INBOX);
    shown.open(&plain);

    shown.press(Id::CopyLink);

    wait_until("the toast", || !shown.said().is_empty());
    assert_eq!(shown.texts(), ["Link copied"]);
    let widget = shown.tester.widget().clone();
    let text = gtk::glib::MainContext::default()
        .block_on(widget.clipboard().read_text_future())
        .expect("the clipboard");
    assert_eq!(
        text.as_deref(),
        Some("https://slowriver.example.org/patience")
    );
    assert_eq!(shown.said()[0].button, None, "a copy has nothing to undo");
}

// --- The popovers hear which article is open --------------------------------------------

#[gtk::test]
fn the_popover_of_edit_tags_hears_which_article_is_open_and_when_none_is() {
    let fixture = Fixture::with_library();
    let (plain, other) = two(&fixture);
    let shown = show(&fixture, INBOX);
    assert_eq!(shown.tester.model().tags.model().item(), None);

    shown.open(&plain);
    shown.tester.process_events();
    assert_eq!(
        shown.tester.model().tags.model().item(),
        Some(plain.item.id)
    );

    shown.open(&other);
    shown.tester.process_events();
    assert_eq!(
        shown.tester.model().tags.model().item(),
        Some(other.item.id)
    );

    shown.send(Input::Item(None));
    shown.tester.process_events();
    assert_eq!(shown.tester.model().tags.model().item(), None);
}

#[gtk::test]
fn the_popover_of_move_to_folder_hears_which_article_is_open_and_when_none_is() {
    start_application();
    let fixture = Fixture::with_library();
    let (plain, other) = two(&fixture);
    let (toasts, _notices) = Notices::collect();
    let tester = ComponentTester::<more::MoreActions>::launch_keeping(
        more::Init {
            services: Services {
                core: fixture.core(),
                toasts,
            },
        },
        fixture.core(),
    );
    let heard = |tester: &ComponentTester<more::MoreActions>| {
        tester.process_events();
        tester.model().popover_item()
    };
    assert_eq!(heard(&tester), None);

    tester.send_input(more::Input::Item(Some(open_of(&plain))));
    assert_eq!(heard(&tester), Some(plain.item.id));

    tester.send_input(more::Input::Item(Some(open_of(&other))));
    assert_eq!(heard(&tester), Some(other.item.id));

    tester.send_input(more::Input::Item(None));
    assert_eq!(heard(&tester), None);
}

// --- More Actions ----------------------------------------------------------------------

#[gtk::test]
fn the_menu_of_more_actions_has_the_items_and_the_groups_of_the_spec() {
    start_application();
    let menu = more::menu();
    let mut groups = Vec::new();
    for section in 0..menu.n_items() {
        let link = menu
            .item_link(section, "section")
            .expect("a section of items");
        let mut items = Vec::new();
        for at in 0..link.n_items() {
            let label = link
                .item_attribute_value(at, "label", None)
                .and_then(|value| value.get::<String>())
                .expect("a label");
            let action = link
                .item_attribute_value(at, "action", None)
                .and_then(|value| value.get::<String>())
                .expect("an action");
            items.push((label, action));
        }
        groups.push(items);
    }
    let item = |label: &str, id: Id| (label.to_owned(), id.detailed_name());
    assert_eq!(
        groups,
        [
            vec![
                item("Open in Browser", Id::OpenInBrowser),
                item("Copy Link", Id::CopyLink)
            ],
            vec![item("Move to Folder…", Id::MoveToFolder)],
            vec![item("Delete", Id::Delete)],
        ]
    );
}

#[gtk::test]
fn the_menu_writes_the_key_of_delete_beside_it_though_it_is_a_typed_key() {
    start_application();
    let menu = more::menu();
    let last = menu
        .item_link(2, "section")
        .expect("the last group is Delete's");
    let accel = last
        .item_attribute_value(0, "accel", None)
        .and_then(|value| value.get::<String>());
    assert_eq!(accel.as_deref(), Some("Delete"));
}

#[gtk::test]
fn the_buttons_have_a_name_and_a_key_in_their_tooltips() {
    let fixture = Fixture::with_library();
    let shown = show(&fixture, INBOX);
    let buttons = crate::testing::widget_inspection::find_all_descendants_by_type::<gtk::Button>(
        shown.tester.widget(),
    );
    let tooltip = |id: Id| {
        buttons
            .iter()
            .find(|button| button.action_name().as_deref() == Some(&id.detailed_name()))
            .and_then(gtk::prelude::WidgetExt::tooltip_markup)
            .map(|text| text.to_string())
    };

    assert_eq!(
        tooltip(Id::Archive),
        Some(Id::Archive.tooltip_markup(false))
    );
    assert_eq!(
        tooltip(Id::Favorite),
        Some(Id::Favorite.tooltip_markup(false))
    );
    assert!(tooltip(Id::Archive).is_some_and(|text| text.contains("Archive")));
}

#[gtk::test]
fn the_star_says_whether_it_is_on_to_a_screen_reader() {
    let fixture = Fixture::with_library();
    let plain = fixture.row(sample::PLAIN);
    let shown = show(&fixture, INBOX);
    shown.open(&plain);
    shown.tester.process_events();
    let star = crate::testing::widget_inspection::find_all_descendants_by_type::<gtk::Button>(
        shown.tester.widget(),
    )
    .into_iter()
    .find(|button| button.action_name().as_deref() == Some("win.favorite"))
    .expect("the star");

    assert_eq!(star.accessible_role(), gtk::AccessibleRole::ToggleButton);
    assert!(gtk::test_accessible_has_state(
        &star,
        gtk::AccessibleState::Pressed
    ));
}

#[gtk::test]
fn delete_is_the_one_entry_of_more_actions_in_the_destructive_color() {
    start_application();
    let fixture = Fixture::with_library();
    let (toasts, _notices) = Notices::collect();
    let tester = ComponentTester::<more::MoreActions>::launch_keeping(
        more::Init {
            services: Services {
                core: fixture.core(),
                toasts,
            },
        },
        fixture.core(),
    );
    let window = gtk::Window::new();
    let probe = gtk::Label::new(Some("x"));
    probe.add_css_class("error");
    let both = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    both.append(tester.widget());
    both.append(&probe);
    window.set_child(Some(&both));
    window.present();
    wait_until("the window", || window.is_mapped());
    tester.widget().popup();
    crate::testing::display::run_for(Duration::from_millis(200));

    let popover = tester.widget().popover().expect("the menu");
    let red: Vec<String> =
        crate::testing::widget_inspection::find_all_descendants_by_type::<gtk::Label>(&popover)
            .into_iter()
            .filter(|label| label.color() == probe.color())
            .map(|label| label.text().to_string())
            .collect();
    assert!(red.contains(&"Delete".to_owned()), "{red:?}");
    assert!(red.iter().all(|text| text == "Delete"), "{red:?}");
    window.destroy();
}
