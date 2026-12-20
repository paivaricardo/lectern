// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The actions of an article and their Undo through the whole window (TAR-069):
//! the keys reach the screen of the actions, the toasts reach the window, and
//! Ctrl+Z takes back, in order, what was done in three different places.

use lectern_core::facade::events::Articles;
use lectern_core::facade::notice::{Change, Notice as SyncNotice, Reason};
use lectern_core::facade::row::Row;
use lectern_core::facade::undo::{UndoOutcome, Undone};
use relm4::gtk;
use relm4::gtk::glib;

use super::tests::{open_on, open_scripted};
use super::*;
use crate::contract::{Destination, ItemId, INBOX};
use crate::testing::display::{press_together, settle, wait_until};
use crate::testing::fixture::{sample, Fixture};
use crate::testing::widget_inspection::find_descendant_by_type;
use crate::testing::ComponentTester;

fn selected(shell: &ComponentTester<Window>) -> Option<ItemId> {
    shell.model().list.model().selected()
}

fn chosen(view: View, name: &str) -> Msg {
    Msg::Sections(sections::Output::ViewChosen {
        view,
        name: name.to_owned(),
    })
}

/// The core's answer about an article, waited for on this thread's loop.
fn row_of(core: &AppCore, item: ItemId) -> Result<Row, lectern_core::facade::FacadeError> {
    glib::MainContext::default().block_on(core.item(item))
}

/// What the toast on screen says.
fn toast_says(shell: &ComponentTester<Window>) -> Option<String> {
    shell
        .model()
        .showing
        .as_ref()
        .map(|showing| showing.said.clone())
}

fn search_text(shell: &ComponentTester<Window>) -> String {
    let entry: gtk::SearchEntry =
        find_descendant_by_type(shell.model().list.widget()).expect("the search entry");
    entry.text().to_string()
}

/// The article that the reader shows: chosen in the section, or among the
/// results of a search.
fn in_the_reader(shell: &ComponentTester<Window>) -> Option<ItemId> {
    shell.model().item.map(|item| item.id)
}

/// Chooses the article in the real list, as the person does, and waits until
/// the window has told the reader.
fn select(shell: &ComponentTester<Window>, row: &Row) {
    shell.model().list.emit(list::Input::Select(row.item.id));
    wait_until("the article chosen in the list", || {
        shell.process_events();
        in_the_reader(shell) == Some(row.item.id)
    });
    settle();
}

#[gtk::test]
fn three_undos_in_a_row_take_back_three_actions_each_in_its_own_place() {
    let fixture = Fixture::with_library();
    let archived = fixture.row(sample::PLAIN);
    let deleted = fixture.row(sample::NO_TEXT_TO_SHOW);
    let unfavorited = fixture.row(sample::FAVORITE_ON_THE_WAY);
    let core = fixture.core();
    let shell = open_on(fixture.core(), fixture);

    // 1. Archive, in Inbox.
    select(&shell, &archived);
    shell.send_input(Msg::Action(Id::Archive));
    wait_until("the toast of the archive", || {
        shell.process_events();
        toast_says(&shell).as_deref() == Some("Article archived")
    });

    // 2. Delete, in a search that is open.
    shell.model().list.emit(list::Input::Search {
        text: "nothing".to_owned(),
        item: None,
    });
    wait_until("the search", || {
        shell.process_events();
        shell.model().search.as_deref() == Some("nothing")
    });
    settle();
    select(&shell, &deleted);
    shell.send_input(Msg::Action(Id::Delete));
    wait_until("the toast of the delete", || {
        shell.process_events();
        toast_says(&shell).as_deref() == Some("Article deleted")
    });

    // 3. A favorite taken out, in Favorites.
    shell.send_input(Msg::List(list::Output::Searching(None)));
    shell.send_input(chosen(View::Liked, "Favorites"));
    shell.process_events();
    select(&shell, &unfavorited);
    shell.send_input(Msg::Action(Id::Favorite));
    wait_until("the core to have it unliked", || {
        shell.process_events();
        row_of(&core, unfavorited.item.id).is_ok_and(|row| !row.item.liked)
    });
    wait_until("the like on the undo list", || {
        core.last_undo() == Some(UndoKind::Like(false))
    });

    // Ctrl+Z, when the list has heard of the unlike and moved on: a person is
    // slower than the events of the core.
    settle();
    // The favorite comes back, and the person is in Favorites.
    shell.send_input(Msg::Undo(None));
    wait_until("the favorite", || {
        shell.process_events();
        row_of(&core, unfavorited.item.id).is_ok_and(|row| row.item.liked)
    });
    wait_until("the core's next entry", || {
        core.last_undo() == Some(UndoKind::Delete)
    });
    settle();
    assert_eq!(shell.model().view, View::Liked);
    wait_until("the favorite chosen once its row is there", || {
        shell.process_events();
        selected(&shell) == Some(unfavorited.item.id)
    });

    // Ctrl+Z again: the article is back, in Inbox, with the search of the
    // delete open and the article selected.
    shell.send_input(Msg::Undo(None));
    wait_until("the deleted article", || {
        shell.process_events();
        row_of(&core, deleted.item.id).is_ok()
    });
    wait_until("the place of the delete", || {
        shell.process_events();
        shell.model().view == INBOX && in_the_reader(&shell) == Some(deleted.item.id)
    });
    assert_eq!(search_text(&shell), "nothing");
    assert_eq!(core.last_undo(), Some(UndoKind::Move(Destination::Archive)));

    // And the third: the archive is taken back, in Inbox, the article selected.
    shell.send_input(Msg::Undo(None));
    wait_until("the archived article", || {
        shell.process_events();
        row_of(&core, archived.item.id).is_ok_and(|row| !row.item.archived)
    });
    wait_until("the place of the archive", || {
        shell.process_events();
        selected(&shell) == Some(archived.item.id)
    });
    assert_eq!(shell.model().view, INBOX);
    assert_eq!(core.last_undo(), None, "the list is empty");
    // Another Ctrl+Z has nothing left to do.
    shell.send_input(Msg::Undo(None));
    settle();
    assert_eq!(core.last_undo(), None);
}

#[gtk::test]
fn the_undo_of_a_favorite_goes_back_to_the_section_where_the_like_happened() {
    let fixture = Fixture::with_library();
    let favorite = fixture.row(sample::FAVORITE_ON_THE_WAY);
    let core = fixture.core();
    let shell = open_on(fixture.core(), fixture);
    shell.send_input(chosen(View::Liked, "Favorites"));
    shell.process_events();
    select(&shell, &favorite);
    shell.send_input(Msg::Action(Id::Favorite));
    wait_until("the like on the undo list", || {
        core.last_undo() == Some(UndoKind::Like(false))
    });
    settle();
    // The person went to the Archive before pressing Ctrl+Z.
    shell.send_input(chosen(View::Archive, "Archive"));
    shell.process_events();

    shell.send_input(Msg::Undo(None));

    wait_until("the favorite", || {
        shell.process_events();
        row_of(&core, favorite.item.id).is_ok_and(|row| row.item.liked)
    });
    wait_until("Favorites, with the article chosen", || {
        shell.process_events();
        shell.model().view == View::Liked && selected(&shell) == Some(favorite.item.id)
    });
}

#[gtk::test]
fn the_undo_of_a_favorite_goes_back_to_the_search_where_the_like_happened() {
    let fixture = Fixture::with_library();
    let plain = fixture.row(sample::PLAIN);
    let core = fixture.core();
    let shell = open_on(fixture.core(), fixture);
    shell.model().list.emit(list::Input::Search {
        text: "river".to_owned(),
        item: None,
    });
    wait_until("the search", || {
        shell.process_events();
        shell.model().search.as_deref() == Some("river")
    });
    select(&shell, &plain);
    shell.send_input(Msg::Action(Id::Favorite));
    wait_until("the like on the undo list", || {
        core.last_undo() == Some(UndoKind::Like(true))
    });
    settle();
    // The search is closed and the person is elsewhere.
    shell.send_input(Msg::List(list::Output::Searching(None)));
    shell.send_input(chosen(View::Archive, "Archive"));
    shell.process_events();

    shell.send_input(Msg::Undo(None));

    wait_until("the like taken back", || {
        shell.process_events();
        row_of(&core, plain.item.id).is_ok_and(|row| !row.item.liked)
    });
    wait_until("the search of the like", || {
        shell.process_events();
        shell.model().view == INBOX && search_text(&shell) == "river"
    });
}

#[gtk::test]
fn what_an_undo_came_to_is_said_when_the_person_cannot_see_it() {
    let (shell, script) = open_scripted(Fixture::new());
    let id = script.entry(UndoKind::Delete);
    let undone = |outcome| Undone {
        id,
        kind: UndoKind::Delete,
        outcome,
        item: None,
        place: None,
    };

    shell.send_input(Msg::Undone(Ok(Some(undone(UndoOutcome::SavedAgain)))));
    wait_until("the sentence", || {
        shell.process_events();
        toast_says(&shell).as_deref()
            == Some("Article saved again on Instapaper, without its highlights")
    });
    assert!(
        shell
            .model()
            .showing
            .as_ref()
            .is_some_and(|showing| showing.undo.is_none()),
        "what it says cannot be undone"
    );

    // Everything as it was: the article coming back is the answer.
    shell.send_input(Msg::Notice(Notice::plain("Something else")));
    wait_until("the other toast", || {
        shell.process_events();
        toast_says(&shell).as_deref() == Some("Something else")
    });
    shell.send_input(Msg::Undone(Ok(Some(undone(UndoOutcome::Reverted)))));
    shell.process_events();
    settle();
    assert_eq!(toast_says(&shell).as_deref(), Some("Something else"));
}

#[gtk::test]
fn a_refusal_from_instapaper_comes_after_the_toast_and_ctrl_z_still_takes_the_action_back() {
    let fixture = Fixture::with_library();
    let archived = fixture.row(sample::PLAIN);
    let core = fixture.core();
    let shell = open_on(fixture.core(), fixture);
    select(&shell, &archived);
    shell.send_input(Msg::Action(Id::Archive));
    wait_until("the toast of the archive", || {
        shell.process_events();
        toast_says(&shell).as_deref() == Some("Article archived")
    });
    shell.send_input(chosen(View::Liked, "Favorites"));
    shell.process_events();

    // Later, Instapaper does not take the move.
    shell.send_input(Msg::Core(Event::Notice(SyncNotice::Refused {
        change: Change::Move,
        item: Some(archived.item.id),
        reason: Reason::NotAccepted,
    })));

    // One toast at a time: this comes when the one with the button ends.
    wait_until("the notice", || {
        shell.process_events();
        toast_says(&shell).is_some_and(|text| text.starts_with("Instapaper did not take a move"))
    });
    assert!(
        shell
            .model()
            .showing
            .as_ref()
            .is_some_and(|showing| showing.undo.is_none()),
        "the button is gone with the toast"
    );
    // The entry is the core's, and Ctrl+Z still has it, and its place.
    assert_eq!(core.last_undo(), Some(UndoKind::Move(Destination::Archive)));
    shell.send_input(Msg::Undo(None));
    wait_until("the article back", || {
        shell.process_events();
        row_of(&core, archived.item.id).is_ok_and(|row| !row.item.archived)
    });
    wait_until("the place where it happened", || {
        shell.process_events();
        shell.model().view == INBOX && selected(&shell) == Some(archived.item.id)
    });
}

#[gtk::test]
fn an_archived_article_leaves_the_inbox_and_stays_in_favorites() {
    for (view, name, leaves) in [(INBOX, "Inbox", true), (View::Liked, "Favorites", false)] {
        let fixture = Fixture::with_library();
        let favorite = fixture.row(sample::FAVORITE_ON_THE_WAY);
        let core = fixture.core();
        let shell = open_on(fixture.core(), fixture);
        shell.send_input(chosen(view, name));
        shell.process_events();
        select(&shell, &favorite);
        assert_eq!(selected(&shell), Some(favorite.item.id));

        shell.send_input(Msg::Action(Id::Archive));

        wait_until("the core to have it archived", || {
            shell.process_events();
            row_of(&core, favorite.item.id).is_ok_and(|row| row.item.archived)
        });
        settle();
        // The real list chooses the next row at once when the article left
        // the section, and keeps the choice when it stayed.
        assert_eq!(selected(&shell) != Some(favorite.item.id), leaves, "{name}");
    }
}

/// The toast of an action that was taken back is no longer true.
#[gtk::test]
fn ctrl_z_takes_the_toast_of_its_action_away_and_leaves_the_toast_of_another() {
    let fixture = Fixture::with_articles(3);
    let core = fixture.core();
    let shell = open_on(fixture.core(), fixture);
    for (id, words) in [
        (Id::Archive, "Article archived"),
        (Id::Delete, "Article deleted"),
    ] {
        shell.model().list.emit(list::Input::Select(ItemId(3)));
        wait_until("the article", || {
            shell.process_events();
            selected(&shell) == Some(ItemId(3))
        });
        settle();
        shell.send_input(Msg::Action(id));
        wait_until("the toast", || {
            shell.process_events();
            toast_says(&shell).as_deref() == Some(words)
        });
        shell.send_input(Msg::Undo(None));
        wait_until("the article back", || {
            shell.process_events();
            core.last_undo().is_none() && selected(&shell) == Some(ItemId(3))
        });
        settle();
        // At once, not when its own time runs out ten seconds later.
        assert_eq!(toast_says(&shell), None, "{words}");
    }

    shell.send_input(Msg::Action(Id::Archive));
    wait_until("the toast", || {
        shell.process_events();
        toast_says(&shell).as_deref() == Some("Article archived")
    });
    shell.send_input(Msg::Notice(Notice::plain("Link copied")));
    shell.send_input(Msg::Undo(None));
    wait_until("the undo", || {
        shell.process_events();
        core.last_undo().is_none()
    });
    settle();
    assert_eq!(toast_says(&shell).as_deref(), Some("Link copied"));
}

#[gtk::test]
fn a_ctrl_z_that_arrives_with_the_action_before_it_takes_that_one_back() {
    use gtk::gdk::{Key, ModifierType};

    let fixture = Fixture::with_articles(5);
    let core = fixture.core();
    let shell = open_on(fixture.core(), fixture);
    shell.model().list.emit(list::Input::Select(ItemId(5)));
    settle();
    shell.send_input(Msg::Action(Id::Delete));
    wait_until("the next article", || {
        shell.process_events();
        selected(&shell) == Some(ItemId(4))
    });
    settle();

    press_together(&[
        (Key::a, ModifierType::empty()),
        (Key::z, ModifierType::CONTROL_MASK),
    ]);
    settle();

    assert!(row_of(&core, ItemId(4)).is_ok_and(|row| !row.item.archived));
    assert!(row_of(&core, ItemId(5)).is_err(), "the delete stays");
    assert_eq!(core.last_undo(), Some(UndoKind::Delete));
}

/// The Undo that is sent right after the action it is for goes after it, by
/// the same queue, whichever way each one was fired.
#[gtk::test]
fn an_undo_sent_right_after_an_action_takes_that_action_back_and_not_the_one_before() {
    let fixture = Fixture::with_articles(5);
    let core = fixture.core();
    let shell = open_on(fixture.core(), fixture);
    shell.model().list.emit(list::Input::Select(ItemId(5)));
    settle();
    shell.send_input(Msg::Action(Id::Delete));
    wait_until("the next article", || {
        shell.process_events();
        selected(&shell) == Some(ItemId(4))
    });
    settle();

    shell.send_input(Msg::Action(Id::Archive));
    shell.send_input(Msg::Action(Id::Undo));
    wait_until("the Undo of the archive", || {
        shell.process_events();
        core.last_undo() == Some(UndoKind::Delete)
    });
    settle();

    assert!(row_of(&core, ItemId(4)).is_ok_and(|row| !row.item.archived));
    assert!(row_of(&core, ItemId(5)).is_err(), "the delete stays");
}

/// What the sync found does not take the Undo of the person's own action.
#[gtk::test]
fn a_notice_of_the_sync_waits_for_the_toast_with_an_undo_and_the_persons_next_action_does_not() {
    let fixture = Fixture::with_articles(3);
    let core = fixture.core();
    let shell = open_on(fixture.core(), fixture);
    shell.model().list.emit(list::Input::Select(ItemId(3)));
    wait_until("the article", || {
        shell.process_events();
        selected(&shell) == Some(ItemId(3))
    });
    settle();
    shell.send_input(Msg::Action(Id::Archive));
    wait_until("the toast with its Undo", || {
        shell.process_events();
        toast_says(&shell).as_deref() == Some("Article archived")
    });
    let sync = words::notice(&SyncNotice::Unreadable).expect("words");

    shell.send_input(Msg::Core(Event::Notice(SyncNotice::Unreadable)));
    settle();
    assert_eq!(toast_says(&shell).as_deref(), Some("Article archived"));
    assert!(
        shell
            .model()
            .showing
            .as_ref()
            .is_some_and(|showing| showing.undo.is_some()),
        "the Undo is still there"
    );

    // The toast ends: the notice comes.
    shell
        .model()
        .showing
        .as_ref()
        .expect("a toast")
        .toast
        .dismiss();
    wait_until("the notice that waited", || {
        shell.process_events();
        toast_says(&shell).as_deref() == Some(sync.as_str())
    });
    assert!(core.last_undo().is_some(), "the entry is still the core's");

    // The person's own next action takes the place at once, with the notice
    // of the sync still to wait for it.
    wait_until("the next article", || {
        shell.process_events();
        selected(&shell) == Some(ItemId(2))
    });
    settle();
    shell.send_input(Msg::Action(Id::Delete));
    wait_until("the toast of the delete", || {
        shell.process_events();
        toast_says(&shell).as_deref() == Some("Article deleted")
    });
    shell.send_input(Msg::Core(Event::Notice(SyncNotice::Unreadable)));
    shell.send_input(Msg::Notice(Notice::plain("Link copied")));
    wait_until("the person's own toast", || {
        shell.process_events();
        toast_says(&shell).as_deref() == Some("Link copied")
    });
}

/// Ctrl+Z goes the way of the key it is for, through the queue of the list: by
/// a shorter one it would come first to the actions, which send the commands.
#[gtk::test]
fn ctrl_z_comes_to_the_actions_after_the_key_that_came_before_it() {
    for first in [Id::Archive, Id::Delete, Id::Favorite] {
        let fixture = Fixture::with_articles(5);
        let shell = open_on(fixture.core(), fixture);
        shell.model().list.emit(list::Input::Select(ItemId(5)));
        settle();
        let before = actions::seam::heard().len();

        shell.send_input(Msg::Action(first));
        shell.send_input(Msg::Action(Id::Undo));
        wait_until("both", || {
            shell.process_events();
            actions::seam::heard().len() == before + 2
        });

        assert_eq!(actions::seam::heard()[before..], [first, Id::Undo]);
    }
}

fn refused(change: Change) -> Msg {
    Msg::Core(Event::Notice(SyncNotice::Refused {
        change,
        item: None,
        reason: Reason::NotAccepted,
    }))
}

fn with_undo(text: &str, undo: UndoId) -> Msg {
    Msg::Notice(Notice {
        text: text.to_owned(),
        button: Some(Button::Undo(undo)),
        disconnect: None,
        stays: false,
    })
}

/// Closes the toast on screen by its cross, and gives what comes after it.
fn after_closing(shell: &ComponentTester<Window>) -> Option<String> {
    let showing = shell.model();
    let toast = showing.showing.as_ref().expect("a toast").toast.clone();
    drop(showing);
    toast.dismiss();
    settle();
    shell.process_events();
    toast_says(shell)
}

/// The notice of the sync comes a moment before the toast of an action, in the
/// same turn: the Undo is what stays, and the notice is told after it.
#[gtk::test]
fn a_notice_of_the_sync_never_takes_an_undo_away_and_is_told_after_it() {
    let fixture = Fixture::with_articles(3);
    let (core, script) = fixture.scripted();
    let shell = open_on(core, fixture);
    settle();
    let undo = script.entry(UndoKind::Delete);

    shell.send_input(refused(Change::Move));
    shell.send_input(refused(Change::Like));
    shell.send_input(with_undo("Article deleted", undo));
    settle();
    shell.process_events();

    assert_eq!(toast_says(&shell).as_deref(), Some("Article deleted"));
    let says = |what: &str| {
        let words = format!("Instapaper did not take {what}");
        move |text: Option<String>| {
            assert!(
                (text.as_ref()).is_some_and(|text| text.starts_with(&words)),
                "{words}: {text:?}"
            );
        }
    };
    says("a move")(after_closing(&shell));
    says("a favorite")(after_closing(&shell));
    assert_eq!(after_closing(&shell), None, "each one once");
}

/// The Undo is pressed, its toast goes and the notice that waited comes; what
/// the undo came to takes its place at once, and the notice comes back: once,
/// or it would follow whoever archives one article after another.
#[gtk::test]
fn a_notice_of_the_sync_that_lost_its_place_comes_back_once() {
    let fixture = Fixture::with_articles(3);
    let (core, script) = fixture.scripted();
    let shell = open_on(core, fixture);
    settle();
    let undo = script.entry(UndoKind::Delete);
    shell.send_input(with_undo("Article deleted", undo));
    shell.send_input(refused(Change::Move));
    settle();
    assert_eq!(toast_says(&shell).as_deref(), Some("Article deleted"));
    let notice = after_closing(&shell);
    assert!(notice.is_some());

    shell.send_input(Msg::Undone(Ok(Some(Undone {
        id: undo,
        kind: UndoKind::Delete,
        outcome: UndoOutcome::OnlyHere,
        item: None,
        place: None,
    }))));
    settle();
    shell.process_events();
    assert_eq!(
        toast_says(&shell).as_deref(),
        Some("Article restored, but only in Lectern")
    );
    assert_eq!(after_closing(&shell), notice, "it comes back");

    shell.send_input(Msg::Notice(Notice::plain("Link copied")));
    settle();
    shell.process_events();
    assert_eq!(toast_says(&shell).as_deref(), Some("Link copied"));
    assert_eq!(after_closing(&shell), None, "and not twice");
}

/// A sync that goes wrong says many things at once, and an Undo may be on
/// screen: three of them wait, in the order they came, and no more.
#[gtk::test]
fn at_most_three_notices_of_the_sync_wait_for_an_undo() {
    let fixture = Fixture::with_articles(3);
    let (core, script) = fixture.scripted();
    let shell = open_on(core, fixture);
    settle();
    let undo = script.entry(UndoKind::Delete);
    shell.send_input(with_undo("Article deleted", undo));
    for change in [
        Change::Move,
        Change::Like,
        Change::Delete,
        Change::Save,
        Change::AddTag,
    ] {
        shell.send_input(refused(change));
    }
    settle();
    shell.process_events();

    let told: Vec<Option<String>> = (0..4).map(|_| after_closing(&shell)).collect();

    for (text, change) in told
        .iter()
        .zip([Change::Move, Change::Like, Change::Delete])
    {
        let notice = SyncNotice::Refused {
            change,
            item: None,
            reason: Reason::NotAccepted,
        };
        assert_eq!(*text, words::notice(&notice), "{change:?}");
    }
    assert_eq!(told[3], None);
}

/// What of the archive reaches the list after the Undo has been answered.
#[derive(Debug, Clone, Copy)]
enum Late {
    /// The core's event that the article left the section.
    TheDeparture,
    /// The window's own reading of where the article is, which says that it
    /// left.
    TheReading,
}

/// The toast comes with the answer of the archive, and the list hears of the
/// departure by its own stream, so an Undo can be answered before the list
/// knows that the article left. The article that the Undo brings back is the
/// one in front of the person, whichever of the news comes first (TAR-080).
#[gtk::test]
fn an_article_that_an_undo_brings_back_is_selected_when_the_departure_comes_after_the_undo() {
    undo_before_the_news(Late::TheDeparture);
}

#[gtk::test]
fn an_article_that_an_undo_brings_back_is_selected_when_the_reading_comes_after_the_undo() {
    undo_before_the_news(Late::TheReading);
}

fn undo_before_the_news(late: Late) {
    {
        let fixture = Fixture::with_articles(3);
        let (core, script) = fixture.scripted();
        let world = std::sync::Arc::clone(&script);
        script.on.move_to.answer_with(move |(item, to)| {
            let mut rows = world.world.lock().expect("a lock");
            let row = rows
                .iter_mut()
                .find(|row| row.item.id == *item)
                .expect("an article of the library");
            row.item.archived = *to == Destination::Archive;
            drop(rows);
            Ok(Some(world.entry(UndoKind::Move(*to))))
        });
        *script.undone_item.lock().expect("a lock") = Some(ItemId(3));
        let shell = open_on(core, fixture);
        shell.model().list.emit(list::Input::Select(ItemId(3)));
        wait_until("the article", || {
            shell.process_events();
            in_the_reader(&shell) == Some(ItemId(3))
        });
        settle();

        // Nothing of the archive reaches the list until the test says so.
        let reading = script.on.item.hold();
        let news = script.on.rows.hold();
        shell.send_input(Msg::Action(Id::Archive));
        wait_until("the toast", || {
            shell.process_events();
            toast_says(&shell).as_deref() == Some("Article archived")
        });
        let gone = script
            .world
            .lock()
            .expect("a lock")
            .iter()
            .find(|row| row.item.id == ItemId(3))
            .cloned()
            .expect("the article");
        assert!(gone.item.archived, "{late:?}");
        let changed = Event::Articles(Articles::Changed {
            items: vec![ItemId(3)],
        });
        if matches!(late, Late::TheDeparture) {
            shell.model().list.emit(list::Input::Core(changed.clone()));
            wait_until("the list to ask for the article", || {
                shell.process_events();
                news.arrived() == 1
            });
        }
        assert_eq!(selected(&shell), Some(ItemId(3)), "{late:?}");

        // The Undo is answered first: the article is in the inbox again.
        for row in script.world.lock().expect("a lock").iter_mut() {
            row.item.archived = false;
        }
        shell.send_input(Msg::Undo(None));
        wait_until("the toast to go", || {
            shell.process_events();
            toast_says(&shell).is_none()
        });
        settle();

        // Then the news of the archive, and then the news of the Undo.
        reading.open();
        match late {
            Late::TheDeparture => assert!(news.answer(vec![gone]), "{late:?}"),
            Late::TheReading => assert!(reading.answer(gone), "{late:?}"),
        }
        shell.process_events();
        settle();
        news.open();
        shell.model().list.emit(list::Input::Core(changed));
        settle();

        assert_eq!(selected(&shell), Some(ItemId(3)), "{late:?}: in the list");
        assert_eq!(
            in_the_reader(&shell),
            Some(ItemId(3)),
            "{late:?}: in the reader"
        );
    }
}
