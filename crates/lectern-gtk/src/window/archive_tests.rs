// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The keys of an article with the real list, in the whole window (TAR-069):
//! A held down, or pressed ten times, archives each article once and chooses
//! the next one, however late the events of the core come; and a key on an
//! article that was archived a moment ago never adds a second entry to the
//! Undo.

use std::sync::Arc;

use gtk::gdk::{Key, ModifierType};
use lectern_core::facade::events::Articles;
use lectern_core::facade::undo::UndoKind;
use lectern_core::facade::Event;
use relm4::gtk;
use relm4::gtk::prelude::*;

use super::tests::{open_on, window_of};
use super::*;
use crate::contract::{Destination, ItemId};
use crate::testing::display::{hold, press, press_together, settle, wait_until};
use crate::testing::fixture::{sample, Fixture};
use crate::testing::scripted::Script;
use crate::testing::ComponentTester;

const NONE: ModifierType = ModifierType::empty();

/// Where the keyboard is when the keys are typed.
#[derive(Debug, Clone, Copy)]
enum Keyboard {
    /// On the rows of the list.
    InTheList,
    /// On a button of the article's header.
    InTheArticle,
}

/// When the core says that articles changed.
#[derive(Debug, Clone, Copy)]
enum Events {
    /// After every key.
    Each,
    /// After every third key: later than the next key.
    EveryThird,
    /// Not before the last key.
    AtTheEnd,
}

/// A window on a core that behaves as the real one does: a move that changes
/// nothing answers `None`, and the list learns of a change only when the test
/// says that the event came.
struct Library {
    shell: ComponentTester<Window>,
    script: Arc<Script>,
    count: i64,
}

fn library(count: i64) -> Library {
    let fixture = Fixture::with_articles(count);
    let (core, script) = fixture.scripted();
    let world = Arc::clone(&script);
    script.on.move_to.answer_with(move |(item, to)| {
        let archived = *to == Destination::Archive;
        let mut rows = world.world.lock().expect("a lock");
        let row = rows
            .iter_mut()
            .find(|row| row.item.id == *item)
            .expect("an article of the library");
        if row.item.archived == archived {
            return Ok(None);
        }
        row.item.archived = archived;
        drop(rows);
        Ok(Some(world.entry(UndoKind::Move(*to))))
    });
    let shell = open_on(core, fixture);
    wait_until("the rows", || {
        shell.process_events();
        shell.model().list.model().selected().is_none() && rows_are_there(&shell)
    });
    Library {
        shell,
        script,
        count,
    }
}

fn rows_are_there(shell: &ComponentTester<Window>) -> bool {
    // The first row is chosen by J when there is one.
    find_first_row(shell).is_some()
}

fn find_first_row(shell: &ComponentTester<Window>) -> Option<gtk::Widget> {
    crate::testing::widget_inspection::find_all_descendants_by_css_class(shell.widget(), "list-row")
        .into_iter()
        .find(gtk::Widget::is_mapped)
}

impl Library {
    /// The core says that these articles changed.
    fn changed(&self, items: impl IntoIterator<Item = i64>) {
        self.shell
            .model()
            .list
            .emit(list::Input::Core(Event::Articles(Articles::Changed {
                items: items.into_iter().map(ItemId).collect(),
            })));
        self.shell.process_events();
    }

    fn selected(&self) -> Option<ItemId> {
        self.shell.model().list.model().selected()
    }

    fn archived(&self) -> Vec<i64> {
        let mut ids: Vec<i64> = self
            .script
            .world
            .lock()
            .expect("a lock")
            .iter()
            .filter(|row| row.item.archived)
            .map(|row| row.item.id.0)
            .collect();
        ids.sort_unstable();
        ids
    }

    fn archive_in_the_world(&self, item: ItemId) {
        let mut world = self.script.world.lock().expect("a lock");
        let row = world
            .iter_mut()
            .find(|row| row.item.id == item)
            .expect("an article");
        row.item.archived = true;
    }

    fn entries(&self) -> usize {
        self.script.undoable.lock().expect("a lock").len()
    }

    /// J chooses the first article, as the person does, with the keyboard
    /// where the test says.
    fn begin(&self, keyboard: Keyboard) {
        let window = window_of(&self.shell);
        self.shell.model().list.emit(list::Input::Focus);
        self.shell.process_events();
        settle();
        // The letters are typed keys: they go to the application when no
        // entry has the keyboard.
        assert!(
            !GtkWindowExt::focus(&window).is_some_and(|focus| focus.is::<gtk::Text>()),
            "no entry has the keyboard"
        );
        press(Key::j, NONE);
        wait_until("the first article", || {
            self.shell.process_events();
            self.selected() == Some(ItemId(self.count))
        });
        // The window tells the reader, and the reader tells the actions.
        settle();
        if matches!(keyboard, Keyboard::InTheArticle) {
            // The buttons of the header take the keyboard once there is an
            // article for them.
            let button = crate::testing::widget_inspection::find_all_descendants_by_type::<
                gtk::Button,
            >(self.shell.model().reader.widget())
            .into_iter()
            .find(|button| {
                button.is_mapped()
                    && button.is_sensitive()
                    && button.icon_name().as_deref() == Some("box-symbolic")
            })
            .expect("a button in the header of the article");
            button.grab_focus();
            wait_until("the keyboard in the article", || {
                self.shell.process_events();
                button.has_focus()
            });
        }
    }
}

/// Ten A with the real list: each article is archived once, in order, and the
/// next one is chosen, whatever the keyboard and the events.
fn ten_keys(keyboard: Keyboard, events: Events) {
    let library = library(12);
    library.begin(keyboard);

    for turn in 1..=10_i64 {
        press(Key::a, NONE);
        // One key is one article: the next is chosen before the next key.
        let archived = ItemId(library.count - turn + 1);
        wait_until("the article to be archived", || {
            library.shell.process_events();
            library.archived().contains(&archived.0)
        });
        match events {
            Events::Each => library.changed([archived.0]),
            Events::EveryThird if turn % 3 == 0 => {
                library.changed((turn - 2..=turn).map(|back| library.count - back + 1));
            }
            Events::EveryThird | Events::AtTheEnd => {}
        }
        if turn < 10 {
            wait_until("the next article to be chosen", || {
                library.shell.process_events();
                library.selected() == Some(ItemId(library.count - turn))
            });
        }
    }
    library.changed(1..=12);
    settle();

    let expected: Vec<i64> = (3..=12).collect();
    assert_eq!(library.archived(), expected, "{keyboard:?}, {events:?}");
    assert_eq!(
        library.entries(),
        10,
        "one entry for each article, and none more: {keyboard:?}, {events:?}"
    );
    wait_until("the next article, with the events in", || {
        library.shell.process_events();
        library.selected() == Some(ItemId(2))
    });
}

#[gtk::test]
fn ten_a_keys_with_the_keyboard_in_the_list_archive_ten_articles_once_each() {
    for events in [Events::Each, Events::EveryThird, Events::AtTheEnd] {
        ten_keys(Keyboard::InTheList, events);
    }
}

#[gtk::test]
fn ten_a_keys_with_the_keyboard_in_the_article_archive_ten_articles_once_each() {
    for events in [Events::Each, Events::EveryThird, Events::AtTheEnd] {
        ten_keys(Keyboard::InTheArticle, events);
    }
}

#[gtk::test]
fn an_a_that_comes_before_any_answer_is_not_a_second_a_on_the_same_article() {
    let library = library(12);
    library.begin(Keyboard::InTheList);
    let held = library.script.on.move_to.hold();

    // Ten at once, as a key held down sends them, before the core has said
    // anything.
    for _ in 0..10 {
        library.shell.send_input(Msg::Action(Id::Archive));
    }
    library.shell.process_events();
    wait_until("the first question", || {
        library.shell.process_events();
        held.arrived() == 1
    });

    // The core answers, one by one, and the key that waited goes after each
    // answer: four articles, and the rest of the keys are not needed.
    let mut answered = 0;
    while answered < 4 {
        wait_until("a question", || {
            library.shell.process_events();
            held.arrived() > answered
        });
        let (item, to) = *library
            .script
            .moved
            .lock()
            .expect("a lock")
            .last()
            .expect("the question");
        assert_eq!(to, Destination::Archive);
        library.archive_in_the_world(item);
        assert!(held.answer(Some(
            library.script.entry(UndoKind::Move(Destination::Archive))
        )));
        answered += 1;
        library.changed([item.0]);
    }
    let asked: Vec<ItemId> = library
        .script
        .moved
        .lock()
        .expect("a lock")
        .iter()
        .map(|(item, _)| *item)
        .collect();
    let mut unique = asked.clone();
    unique.sort_unstable_by_key(|item| item.0);
    unique.dedup();
    assert_eq!(
        asked.len(),
        unique.len(),
        "no article asked twice: {asked:?}"
    );
    assert_eq!(library.entries(), 4, "one entry for each answer");
}

#[gtk::test]
fn a_key_held_down_archives_each_article_once_and_the_events_may_come_at_the_end() {
    let library = library(12);
    library.begin(Keyboard::InTheList);

    // The core answers at once, and the events come after the burst.
    for _ in 0..10 {
        library.shell.send_input(Msg::Action(Id::Archive));
    }
    wait_until("the keys to have been heard", || {
        library.shell.process_events();
        library.entries() >= 1
    });
    settle();
    library.changed(1..=12);
    settle();

    let asked: Vec<i64> = library
        .script
        .moved
        .lock()
        .expect("a lock")
        .iter()
        .map(|(item, _)| item.0)
        .collect();
    let mut unique = asked.clone();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(
        asked.len(),
        unique.len(),
        "no article asked twice: {asked:?}"
    );
    assert_eq!(library.entries(), asked.len(), "one entry for each");
    assert_eq!(library.archived().len(), asked.len());
    // The article that the list chose after the last is not an archived one.
    let chosen = library.selected().expect("an article is chosen");
    assert!(!library.archived().contains(&chosen.0), "{chosen:?}");
}

/// The last rows, with the event later than one key: the list goes back to an
/// article that is archived but still in its rows.
#[gtk::test]
fn a_key_on_an_article_that_the_late_event_gives_back_adds_no_second_entry() {
    let library = library(3);
    library.begin(Keyboard::InTheList);
    // Down to the last row: Article 1.
    library
        .shell
        .model()
        .list
        .emit(list::Input::Select(ItemId(1)));
    wait_until("the last row", || {
        library.shell.process_events();
        library.selected() == Some(ItemId(1))
    });
    settle();

    // Article 1 goes, and the list takes the one before it, Article 2.
    press(Key::a, NONE);
    wait_until("Article 2", || {
        library.shell.process_events();
        library.selected() == Some(ItemId(2))
    });
    // Article 2 goes, and the next row is Article 1, still in the rows
    // because the event is late.
    settle();
    press(Key::a, NONE);
    wait_until("the list went back to Article 1", || {
        library.shell.process_events();
        library.archived() == [1, 2] && library.selected() == Some(ItemId(1))
    });
    settle();

    // A third key on it: the core says that nothing changed.
    press(Key::a, NONE);
    settle();
    library.shell.process_events();
    library.changed([1, 2]);
    settle();

    assert_eq!(library.archived(), [1, 2]);
    assert_eq!(library.entries(), 2, "no third entry on the Undo list");
    assert_eq!(
        library.script.moved.lock().expect("a lock").last(),
        Some(&(ItemId(1), Destination::Archive)),
        "the key asked for what the person saw, and the core said no change"
    );
}

#[gtk::test]
fn in_a_search_the_article_keeps_the_choice_and_outside_it_the_next_row_is_chosen_at_once() {
    for (searching, stays) in [(true, true), (false, false)] {
        let library = library(3);
        library.begin(Keyboard::InTheList);
        if searching {
            library
                .shell
                .send_input(Msg::List(list::Output::Searching(Some("river".to_owned()))));
            settle();
        }

        press(Key::a, NONE);
        wait_until("the article to be archived", || {
            library.shell.process_events();
            library.archived() == [3]
        });
        // No event came: only the key told the list, and only outside a
        // search.
        settle();

        assert_eq!(
            library.selected() == Some(ItemId(3)),
            stays,
            "search {searching}"
        );
    }
}

#[gtk::test]
fn a_window_that_opens_in_favorites_keeps_an_archived_favorite_without_being_told_by_the_sections()
{
    let fixture = Fixture::with_library();
    let favorite = fixture.row(sample::FAVORITE_ON_THE_WAY);
    let (core, script) = fixture.scripted();
    let shell = crate::window::tests::open_in(core, fixture, View::Liked);
    wait_until("the rows", || {
        shell.process_events();
        find_first_row(&shell).is_some()
    });
    shell
        .model()
        .list
        .emit(list::Input::Select(favorite.item.id));
    wait_until("the favorite chosen", || {
        shell.process_events();
        shell.model().list.model().selected() == Some(favorite.item.id)
    });
    settle();

    shell.send_input(Msg::Action(Id::Archive));
    wait_until("the move", || {
        shell.process_events();
        !script.moved.lock().expect("a lock").is_empty()
    });
    settle();

    // Archived articles stay in Favorites: the list was not told that it left.
    assert_eq!(
        shell.model().list.model().selected(),
        Some(favorite.item.id)
    );
}

/// A keyboard repeats a key that is held, faster than the core answers.
#[gtk::test]
fn a_key_that_is_held_acts_once_and_acts_again_when_it_is_pressed_again() {
    let library = library(30);
    library.begin(Keyboard::InTheList);
    let on = &library.script.on;
    let launched = crate::window::browser::seam::launched().len();

    hold(Key::Delete, NONE, 10);
    assert_eq!(on.delete.asked(), [ItemId(30)], "one article, and no other");
    hold(Key::a, NONE, 10);
    assert_eq!(on.move_to.times(), 1);
    // An L that repeats would also fill the Undo list, and the Undo of the
    // delete would leave it.
    hold(Key::l, NONE, 10);
    assert_eq!(on.set_liked.times(), 1);
    hold(Key::o, ModifierType::CONTROL_MASK, 10);
    assert_eq!(crate::window::browser::seam::launched().len(), launched + 1);

    press(Key::Delete, NONE);
    press(Key::Delete, NONE);
    assert_eq!(on.delete.times(), 3, "two presses are two");
}

#[gtk::test]
fn the_keys_that_only_move_go_on_while_they_are_held_and_so_do_the_letters_of_an_entry() {
    let library = library(30);
    library.begin(Keyboard::InTheList);

    hold(Key::j, NONE, 5);
    assert_eq!(
        library.selected(),
        Some(ItemId(24)),
        "the press and five more"
    );

    press(Key::f, ModifierType::CONTROL_MASK);
    hold(Key::a, NONE, 5);
    let entry: gtk::SearchEntry = crate::testing::widget_inspection::find_descendant_by_type(
        library.shell.model().list.widget(),
    )
    .expect("the search entry");
    assert_eq!(entry.text(), "aaaaaa");
    assert_eq!(library.script.on.move_to.times(), 0);
}

/// The window was busy, and hears J and the key that follows it in one go.
#[gtk::test]
fn a_key_that_arrives_with_the_j_before_it_is_for_the_article_that_j_chose() {
    for key in [Key::Delete, Key::a, Key::l] {
        let library = library(12);
        library.begin(Keyboard::InTheList);

        press_together(&[(Key::j, NONE), (key, NONE)]);

        let on = &library.script.on;
        let asked: Vec<ItemId> = (on.delete.asked().into_iter())
            .chain(on.move_to.asked().into_iter().map(|(item, _)| item))
            .chain(on.set_liked.asked().into_iter().map(|(item, _)| item))
            .collect();
        assert_eq!(asked, [ItemId(11)], "{key:?}");
    }
}

#[gtk::test]
fn delete_is_not_a_key_of_the_sections_and_the_letters_are() {
    let library = library(5);
    // The sections are on screen.
    crate::testing::display::resize(&window_of(&library.shell), 1400, 900);
    library.begin(Keyboard::InTheList);
    let row = crate::testing::widget_inspection::find_all_descendants_by_type::<gtk::ListBoxRow>(
        library.shell.model().sections.widget(),
    )
    .into_iter()
    .find(WidgetExt::is_mapped)
    .expect("a section");
    row.grab_focus();
    settle();

    press(Key::Delete, NONE);
    assert_eq!(library.script.on.delete.times(), 0);
    press(Key::a, NONE);
    assert_eq!(library.script.on.move_to.times(), 1);
}

/// The list hears of the change by an event, which may overtake the answer to
/// the command: the key that waits is still for the article that came next.
#[gtk::test]
fn a_key_that_waits_is_kept_when_the_list_moves_on_before_the_answer() {
    let library = library(12);
    library.begin(Keyboard::InTheList);
    let held = library.script.on.move_to.hold();

    library.shell.send_input(Msg::Action(Id::Archive));
    library.shell.send_input(Msg::Action(Id::Archive));
    wait_until("the question", || {
        library.shell.process_events();
        held.arrived() == 1
    });
    library.archive_in_the_world(ItemId(12));
    library.changed([12]);
    wait_until("the next article", || {
        library.shell.process_events();
        library.selected() == Some(ItemId(11))
    });
    assert!(held.answer(Some(
        library.script.entry(UndoKind::Move(Destination::Archive))
    )));

    wait_until("the second question", || {
        library.shell.process_events();
        held.arrived() == 2
    });
    assert_eq!(
        library.script.on.move_to.asked().last(),
        Some(&(ItemId(11), Destination::Archive))
    );
}

/// A, A, and the person chooses another article before the answer: the second
/// A was for the article that left, not for the one chosen by hand.
#[gtk::test]
fn a_choice_by_hand_before_the_answer_forgets_the_keys_that_waited_in_either_order() {
    for event_first in [true, false] {
        let library = library(12);
        library.begin(Keyboard::InTheList);
        let held = library.script.on.move_to.hold();
        library.shell.send_input(Msg::Action(Id::Archive));
        library.shell.send_input(Msg::Action(Id::Archive));
        wait_until("the question", || {
            library.shell.process_events();
            held.arrived() == 1
        });
        let chosen = if event_first {
            // The event moves the list to the next article by itself.
            library.archive_in_the_world(ItemId(12));
            library.changed([12]);
            wait_until("the next article", || {
                library.shell.process_events();
                library.selected() == Some(ItemId(11))
            });
            ItemId(10)
        } else {
            ItemId(11)
        };

        // The person goes on by hand (J).
        library
            .shell
            .model()
            .list
            .emit(list::Input::Action(Id::NextItem));
        wait_until("the choice by hand", || {
            library.shell.process_events();
            library.selected() == Some(chosen)
        });
        settle();
        assert!(held.answer(Some(
            library.script.entry(UndoKind::Move(Destination::Archive))
        )));
        if !event_first {
            library.archive_in_the_world(ItemId(12));
            library.changed([12]);
        }
        settle();
        library.shell.process_events();
        settle();

        assert_eq!(
            library.script.on.move_to.asked(),
            [(ItemId(12), Destination::Archive)],
            "event first: {event_first}"
        );
        assert_eq!(
            library.selected(),
            Some(chosen),
            "event first: {event_first}"
        );
    }
}

/// The only article of the section is archived with the button: the keyboard
/// does not end up nowhere.
#[gtk::test]
fn the_keyboard_is_somewhere_after_the_only_article_is_archived_with_the_button() {
    let library = library(1);
    library.begin(Keyboard::InTheArticle);
    let window = window_of(&library.shell);
    let button = crate::testing::widget_inspection::find_all_descendants_by_type::<gtk::Button>(
        library.shell.model().reader.widget(),
    )
    .into_iter()
    .find(gtk::prelude::WidgetExt::has_focus)
    .expect("the Archive button has the keyboard");

    button.emit_clicked();
    wait_until("the article archived", || {
        library.shell.process_events();
        library.archived() == [1]
    });
    library.changed([1]);
    wait_until("the list without it", || {
        library.shell.process_events();
        library.selected().is_none()
    });
    settle();

    let focus = GtkWindowExt::focus(&window).expect("the keyboard has a place");
    assert!(
        focus.is_sensitive() && focus.is_mapped(),
        "and a place where a key can be heard: {focus:?}"
    );
}

/// A pressed twice before the core answers, and then the person chooses an
/// article by `choose`. What the core was asked.
fn a_twice_and_then(library: &Library, choose: impl Fn(&Library)) -> Vec<ItemId> {
    let begun = library.selected().expect("an article");
    let held = library.script.on.move_to.hold();
    library.shell.send_input(Msg::Action(Id::Archive));
    library.shell.send_input(Msg::Action(Id::Archive));
    wait_until("the question", || {
        library.shell.process_events();
        held.arrived() == 1
    });

    choose(library);
    wait_until("the choice", || {
        library.shell.process_events();
        library.selected() != Some(begun)
    });
    library.archive_in_the_world(begun);
    assert!(held.answer(Some(
        library.script.entry(UndoKind::Move(Destination::Archive))
    )));
    library.changed([begun.0]);
    settle();
    let asked = library.script.on.move_to.asked();
    asked.into_iter().map(|(item, _)| item).collect()
}

/// The list puts the choice back on an article that was saved again: that is
/// no choice, and the next one is the person's.
#[gtk::test]
fn a_key_that_waits_does_not_fall_on_what_j_chose_after_the_article_was_saved_again() {
    let library = library(12);
    library.begin(Keyboard::InTheList);
    press(Key::j, NONE);
    press(Key::j, NONE);
    assert_eq!(library.selected(), Some(ItemId(10)));
    {
        let mut world = library.script.world.lock().expect("a lock");
        let at = (world.iter())
            .position(|row| row.item.id == ItemId(10))
            .expect("a row");
        let mut row = world.remove(at);
        row.item.saved_at = jiff::Timestamp::from_second(90_000_000).expect("a time");
        world.insert(0, row);
    }
    library.changed([10]);
    settle();
    assert_eq!(library.selected(), Some(ItemId(10)), "the same, on top");

    let asked = a_twice_and_then(&library, |_| press(Key::j, NONE));

    assert_eq!(library.selected(), Some(ItemId(12)));
    assert_eq!(asked, [ItemId(10)]);
}

#[gtk::test]
fn a_key_that_waits_does_not_fall_on_the_row_of_an_enter_nor_on_the_last_one_of_end() {
    let enter = list::Input::Activate as fn(u32) -> list::Input;
    for choose in [enter, |_| list::Input::End] {
        let library = library(12);
        library.begin(Keyboard::InTheList);

        let asked = a_twice_and_then(&library, |library| {
            library.shell.model().list.emit(choose(4));
        });

        assert_eq!(asked, [ItemId(12)]);
    }
}
