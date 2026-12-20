// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The odd moments of the popover: the list that goes to another article with
//! an Enter in the queue, the answer that comes late, the sync that changes the
//! chips and the suggestions under what the person does.

use relm4::gtk::gdk::Key;

use super::*;

/// The tags of an article in the library, whatever the screen shows.
fn tags_in_library(rig: &Rig, title: &str) -> Vec<String> {
    let (core, item) = (rig.real(), article(rig, title));
    let row = rig
        .fixture
        .run(async move { core.item(item).await })
        .expect("the article");
    let mut names: Vec<String> = row.tags.into_iter().map(|tag| tag.name).collect();
    names.sort();
    names
}

fn focus(rig: &Rig) -> Option<gtk::Widget> {
    gtk::prelude::RootExt::focus(&rig.window)
}

/// The suggestion that is marked, as the person sees it.
fn marked(rig: &Rig) -> Option<String> {
    buttons(&rig.tags.model().editor.offered)
        .into_iter()
        .find(|button| button.has_css_class("tags-chosen"))
        .and_then(|button| {
            find_all_descendants_by_type::<gtk::Label>(&button)
                .first()
                .map(|label| label.text().to_string())
        })
}

#[gtk::test]
fn enter_in_the_instant_that_the_list_goes_to_another_article_writes_nothing_on_it() {
    let rig = rig();
    let (a, b) = (
        article(&rig, sample::PLAIN),
        article(&rig, sample::FINISHED_LONG_TITLE),
    );
    let before = tags_in_library(&rig, sample::FINISHED_LONG_TITLE);
    rig.open(a);
    rig.wait_for_chips(&["essays"]);
    rig.type_in("mine");

    // The list went to B (A was archived on the phone), and Enter is behind it
    // in the queue.
    rig.tags.send_input(Input::Item(Some(b)));
    rig.entry().emit_activate();
    rig.settle();
    run_a_moment(&rig);

    assert_eq!(tags_in_library(&rig, sample::FINISHED_LONG_TITLE), before);
    assert!(
        !rig.popover().is_visible(),
        "the article of the popover left"
    );
}

#[gtk::test]
fn the_x_in_the_instant_that_the_list_goes_to_another_article_takes_nothing_off_it() {
    let rig = rig();
    let (a, b) = (
        article(&rig, sample::PLAIN),
        article(&rig, sample::FAVORITE_ON_THE_WAY),
    );
    let before = tags_in_library(&rig, sample::FAVORITE_ON_THE_WAY);
    assert!(before.contains(&"essays".to_owned()), "both have it");
    rig.open(a);
    rig.wait_for_chips(&["essays"]);

    rig.tags.send_input(Input::Item(Some(b)));
    buttons(&rig.tags.model().editor.have)[0].emit_clicked();
    rig.settle();
    run_a_moment(&rig);

    assert_eq!(tags_in_library(&rig, sample::FAVORITE_ON_THE_WAY), before);
}

#[gtk::test]
fn a_suggestion_in_that_instant_writes_nothing_on_the_other_article() {
    let rig = rig();
    let (a, b) = (
        article(&rig, sample::PLAIN),
        article(&rig, sample::FINISHED_LONG_TITLE),
    );
    let before = tags_in_library(&rig, sample::FINISHED_LONG_TITLE);
    rig.open(a);
    rig.wait_for_chips(&["essays"]);
    wait_until("the suggestions", || !rig.offered().is_empty());

    rig.tags.send_input(Input::Item(Some(b)));
    buttons(&rig.tags.model().editor.offered)[0].emit_clicked();
    rig.settle();
    run_a_moment(&rig);

    assert_eq!(tags_in_library(&rig, sample::FINISHED_LONG_TITLE), before);
}

/// Time for the core to do what it was asked.
fn run_a_moment(rig: &Rig) {
    crate::testing::display::run_for(std::time::Duration::from_millis(300));
    rig.settle();
}

#[gtk::test]
fn what_is_typed_while_a_tag_is_put_is_the_next_tag_whole() {
    let rig = scripted();
    rig.open_from(&rig.list.clone(), article(&rig, sample::PLAIN));
    let gate = rig.script().on.add_tag.hold();

    rig.keys("one");
    rig.key(Key::Return);
    wait_until("the question", || gate.waiting() == 1);
    // The library is busy, and the person goes on.
    rig.keys("two");
    let meanwhile = rig.entry().text();
    gate.answer(None);
    run_a_moment(&rig);

    assert_eq!(meanwhile, "two", "while it waits");
    assert_eq!(rig.entry().text(), "two", "after the answer");
}

#[gtk::test]
fn a_tag_that_failed_comes_back_to_the_entry_but_not_over_the_next_one() {
    let rig = scripted();
    rig.open(article(&rig, sample::PLAIN));
    let gate = rig.script().on.add_tag.hold();

    rig.type_in("one");
    rig.entry().emit_activate();
    wait_until("the question", || gate.waiting() == 1);
    gate.fail(FacadeError::Offline);
    wait_until("the toast", || rig.notices.all().len() == 1);
    rig.settle();
    assert_eq!(rig.entry().text(), "one");

    rig.entry().emit_activate();
    wait_until("the second question", || gate.waiting() == 1);
    rig.type_in("two");
    gate.fail(FacadeError::Offline);
    wait_until("the second toast", || rig.notices.all().len() == 2);
    rig.settle();
    assert_eq!(rig.entry().text(), "two");
}

#[gtk::test]
fn enter_twice_puts_the_chosen_suggestion_and_not_the_one_after_it_too() {
    let rig = rig();
    rig.open_from(
        &rig.list.clone(),
        article(&rig, sample::FINISHED_LONG_TITLE),
    );
    wait_until("the suggestions", || rig.offered().len() > 2);
    let first = rig.offered()[0].clone();

    rig.key(Key::Down);
    rig.key(Key::Return);
    wait_until("the tag", || !rig.chips().is_empty());
    rig.settle();
    assert_eq!(marked(&rig), None, "nothing is chosen for the next one");
    rig.key(Key::Return);
    run_a_moment(&rig);

    assert_eq!(rig.chips(), [first]);
}

#[gtk::test]
fn the_chosen_suggestion_stays_chosen_when_another_comes_before_it() {
    let rig = rig();
    rig.open(article(&rig, sample::PLAIN));
    rig.type_in("gar");
    rig.wait_for_offer(&["Create “gar”", "garden"]);
    rig.send(Input::Choose(1));
    rig.send(Input::Choose(1));
    assert_eq!(marked(&rig).as_deref(), Some("garden"));

    // A sync brings another, which more articles have: it comes first.
    for title in [sample::FAVORITE_ON_THE_WAY, sample::FINISHED_LONG_TITLE] {
        rig.tag_elsewhere(article(&rig, title), "garage");
    }
    rig.wait_for_offer(&["Create “gar”", "garage", "garden"]);
    rig.settle();

    assert_eq!(marked(&rig).as_deref(), Some("garden"));
}

#[gtk::test]
fn the_keyboard_stays_on_a_chip_when_a_sync_changes_the_others() {
    let rig = rig();
    let item = article(&rig, sample::FAVORITE_ON_THE_WAY);
    rig.open(item);
    rig.wait_for_chips(&["essays", "web"]);
    let web = buttons(&rig.tags.model().editor.have)[1].clone();
    web.grab_focus();
    wait_until("the focus", || web.is_focus());

    rig.tag_elsewhere(item, "from the phone");
    rig.wait_for_chips(&["essays", "from the phone", "web"]);
    rig.settle();

    let web = buttons(&rig.tags.model().editor.have)[2].clone();
    assert!(web.is_focus(), "it is on {:?}", focus(&rig));
}

#[gtk::test]
fn the_keyboard_stays_on_a_suggestion_when_the_library_changes_elsewhere() {
    let rig = rig();
    rig.open(article(&rig, sample::FINISHED_LONG_TITLE));
    wait_until("the suggestions", || rig.offered().len() > 2);
    let before = rig.offered();
    let second = buttons(&rig.tags.model().editor.offered)[1].clone();
    second.grab_focus();
    wait_until("the focus", || second.is_focus());

    rig.send(Input::Core(Box::new(Event::Tags)));
    run_a_moment(&rig);

    assert_eq!(rig.offered(), before);
    let second = buttons(&rig.tags.model().editor.offered)[1].clone();
    assert!(second.is_focus(), "it is on {:?}", focus(&rig));
}

#[gtk::test]
fn the_chips_stay_where_they_were_scrolled_when_one_is_taken_off() {
    let rig = rig();
    let item = article(&rig, sample::FINISHED_LONG_TITLE);
    for number in 0..40 {
        rig.tag_elsewhere(item, &format!("tag number {number:02}"));
    }
    rig.open(item);
    wait_until("the chips", || rig.chips().len() == 40);
    wait_for_frames(&rig.window, 3);
    let scroll = rig.tags.model().editor.scroll.clone();
    let place = scroll.vadjustment();
    place.set_value(150.0);
    wait_for_frames(&rig.window, 2);
    assert!((place.value() - 150.0).abs() < 1.0, "{}", place.value());

    buttons(&rig.tags.model().editor.have)[20].emit_clicked();
    wait_until("the chip to go", || rig.chips().len() == 39);
    wait_for_frames(&rig.window, 3);
    run_a_moment(&rig);

    assert!(
        (place.value() - 150.0).abs() < 1.0,
        "it is at {}",
        place.value()
    );
}

#[gtk::test]
fn an_answer_after_the_popover_closed_does_not_take_the_keyboard() {
    let rig = scripted();
    let item = article(&rig, sample::PLAIN);
    let (add, remove) = (
        rig.script().on.add_tag.hold(),
        rig.script().on.remove_tag.hold(),
    );
    rig.open_from(&rig.list.clone(), item);
    rig.wait_for_chips(&["essays"]);
    rig.type_in("one");
    rig.entry().emit_activate();
    buttons(&rig.tags.model().editor.have)[0].emit_clicked();
    wait_until("both", || add.waiting() == 1 && remove.waiting() == 1);
    rig.key(Key::Escape);
    wait_until("the popover to close", || !rig.popover().is_visible());
    wait_until("the keyboard to go back", || rig.list.is_focus());

    add.answer(None);
    remove.answer(None);
    run_a_moment(&rig);

    assert!(rig.list.is_focus(), "it is on {:?}", focus(&rig));
}

#[gtk::test]
fn no_tags_yet_is_not_said_before_the_library_answered() {
    let rig = scripted();
    let gate = rig.script().on.item.hold();
    rig.open(article(&rig, sample::FAVORITE_ON_THE_WAY));
    wait_until("the question", || gate.waiting() >= 1);

    assert!(!rig.tags.model().editor.none.is_visible(), "it has two");
    gate.answer(rig.fixture.row(sample::FAVORITE_ON_THE_WAY));
    rig.wait_for_chips(&["essays", "web"]);
}

#[gtk::test]
fn two_returns_in_a_row_put_one_tag() {
    let rig = rig();
    rig.open_from(&rig.list.clone(), article(&rig, sample::PLAIN));
    rig.type_in("one");

    rig.entry().emit_activate();
    rig.entry().emit_activate();
    run_a_moment(&rig);

    assert_eq!(rig.chips(), ["essays", "one"]);
    assert_eq!(rig.notices.all(), []);
}

#[gtk::test]
fn escape_closes_the_dialog_of_rename() {
    let rig = rig();
    rig.rename_menu("essays");
    wait_until("the focus", || rig.dialog().focus().is_some());
    rig.key(Key::Escape);
    wait_until("the dialog to go", || !rig.is_dialog_open());
}

#[gtk::test]
fn return_in_the_dialog_renames() {
    let rig = rig();
    rig.rename_menu("essays");
    wait_until("the focus", || rig.dialog().focus().is_some());
    rig.keys("writing");
    assert_eq!(rig.rename_entry().text(), "writing");
    rig.key(Key::Return);
    wait_until("the dialog to go", || !rig.is_dialog_open());
    assert!(rig.names_in_library().contains(&"writing".to_owned()));
}

#[gtk::test]
fn taking_a_tag_off_does_not_select_what_is_being_typed() {
    let rig = rig();
    rig.open_from(
        &rig.list.clone(),
        article(&rig, sample::FAVORITE_ON_THE_WAY),
    );
    rig.wait_for_chips(&["essays", "web"]);
    rig.keys("ha");

    buttons(&rig.tags.model().editor.have)[0].emit_clicked();
    rig.wait_for_chips(&["web"]);
    run_a_moment(&rig);
    rig.keys("lf");

    assert_eq!(rig.entry().text(), "half");
}

#[gtk::test]
fn a_long_name_does_not_stretch_the_chips_of_the_others() {
    let rig = rig();
    let item = article(&rig, sample::PLAIN);
    rig.tag_elsewhere(item, &"long ".repeat(100));
    rig.open(item);
    wait_until("the chips", || rig.chips().len() == 2);
    wait_for_frames(&rig.window, 3);

    let chips = buttons(&rig.tags.model().editor.have);

    assert!(chips[0].width() < 120, "{} wide", chips[0].width());
}

#[gtk::test]
fn a_tag_renamed_elsewhere_changes_its_chip_under_the_open_popover() {
    let rig = rig();
    rig.open(article(&rig, sample::PLAIN));
    rig.wait_for_chips(&["essays"]);

    let (core, tag) = (rig.real(), rig.fixture.tag("essays").id);
    let name = Name::new("writing").expect("a name");
    rig.fixture
        .run(async move { core.rename_tag(tag, name).await })
        .expect("renamed");

    rig.wait_for_chips(&["writing"]);
}

#[gtk::test]
fn a_name_that_exists_is_known_among_many_that_are_used_more() {
    let rig = rig();
    for number in 0..10 {
        for title in [sample::PLAIN, sample::FAVORITE_ON_THE_WAY] {
            rig.tag_elsewhere(article(&rig, title), &format!("rust {number}"));
        }
    }
    rig.tag_elsewhere(article(&rig, sample::PLAIN), "rust");
    rig.open(article(&rig, sample::FINISHED_LONG_TITLE));

    rig.type_in("rust");
    wait_until("the suggestions", || {
        let offered = rig.offered();
        offered.len() >= 6 && offered.iter().all(|text| text.contains("rust"))
    });

    assert!(
        !rig.offered().iter().any(|text| text.starts_with("Create")),
        "{:?}",
        rig.offered()
    );
}

// --- When the choice, the dialog or the article goes away ---------------------

/// What the person sees marked, and whether a screen reader is told of one.
fn marks(rig: &Rig) -> (usize, usize, bool) {
    let chips = buttons(&rig.tags.model().editor.offered);
    let count = |is: &dyn Fn(&gtk::Button) -> bool| chips.iter().filter(|chip| is(chip)).count();
    (
        count(&|chip| chip.has_css_class("tags-chosen")),
        count(&|chip| gtk::test_accessible_has_state(chip, gtk::AccessibleState::Selected)),
        gtk::test_accessible_has_relation(&rig.entry(), gtk::AccessibleRelation::ActiveDescendant),
    )
}

const CHOSEN: (usize, usize, bool) = (1, 1, true);
const NONE: (usize, usize, bool) = (0, 0, false);

#[gtk::test]
fn a_choice_that_failed_is_not_marked_any_more() {
    let rig = scripted();
    rig.open(article(&rig, sample::PLAIN));
    wait_until("the suggestions", || rig.offered().len() > 1);
    rig.script().on.add_tag.fail(FacadeError::Offline);

    rig.send(Input::Choose(1));
    assert_eq!(marks(&rig), CHOSEN);
    rig.enter();
    wait_until("the toast", || !rig.notices.all().is_empty());
    rig.settle();

    // The next Enter would add nothing: nothing may look chosen.
    assert_eq!(marks(&rig), NONE);
}

#[gtk::test]
fn typing_takes_the_mark_away_before_the_library_answers() {
    let rig = scripted();
    rig.open(article(&rig, sample::PLAIN));
    wait_until("the suggestions", || rig.offered().len() > 1);
    rig.send(Input::Choose(1));
    assert_eq!(marks(&rig), CHOSEN);
    let gate = rig.script().on.tags.hold();

    rig.type_in("x");

    wait_until("the question", || gate.waiting() >= 1);
    assert_eq!(marks(&rig), NONE);
}

#[gtk::test]
fn a_choice_does_not_wait_for_the_next_article() {
    let rig = scripted();
    rig.open(article(&rig, sample::PLAIN));
    wait_until("the suggestions", || rig.offered().len() > 1);
    rig.send(Input::Choose(1));
    assert_eq!(marks(&rig), CHOSEN);
    let gate = rig.script().on.tags.hold();

    rig.send(Input::Item(Some(article(
        &rig,
        sample::FINISHED_LONG_TITLE,
    ))));
    wait_until("the popover to close", || !rig.popover().is_visible());
    rig.settle();
    rig.send(Input::Action(Id::EditTags));
    wait_until("the question", || gate.waiting() >= 1);

    assert_eq!(marks(&rig), NONE);
}

#[gtk::test]
fn a_chosen_chip_that_a_sync_takes_away_leaves_no_mark() {
    let rig = rig();
    let item = article(&rig, sample::PLAIN);
    rig.open(item);
    rig.type_in("gard");
    rig.wait_for_offer(&["Create “gard”", "garden"]);
    rig.send(Input::Choose(-1));
    assert_eq!(marks(&rig), CHOSEN);

    rig.tag_elsewhere(item, "garden");
    rig.wait_for_offer(&["Create “gard”"]);
    rig.settle();

    assert_eq!(marks(&rig), NONE);
    assert!(rig.tags.model().chosen.is_none());
}

#[gtk::test]
fn a_rename_refused_after_the_dialog_closed_speaks_of_the_tag_too() {
    for (error, words) in [
        (
            LibraryError::NotFound,
            "That tag is no longer in your library.",
        ),
        (
            LibraryError::Duplicate,
            "A tag with that name already exists.",
        ),
    ] {
        let rig = scripted();
        rig.rename_menu("essays");
        let gate = rig.script().on.rename_tag.hold();
        rig.type_name("writing");
        rig.rename_button().emit_clicked();
        wait_until("the question", || gate.waiting() == 1);
        rig.cancel();
        wait_until("the dialog to go", || !rig.is_dialog_open());

        gate.fail(FacadeError::Library(error));
        wait_until("the toast", || !rig.notices.all().is_empty());

        assert_eq!(rig.notices.all(), [Notice::plain(words.to_owned())]);
    }
}

#[gtk::test]
fn what_was_typed_for_an_article_that_the_list_left_is_there_when_it_opens_again() {
    let rig = rig();
    let (a, b) = (
        article(&rig, sample::PLAIN),
        article(&rig, sample::FINISHED_LONG_TITLE),
    );
    rig.open_from(&rig.list.clone(), a);
    rig.keys("half a wor");

    // The person did nothing: the list went on by itself.
    rig.send(Input::Item(Some(b)));
    wait_until("the popover to close", || !rig.popover().is_visible());
    rig.open(b);
    assert_eq!(rig.entry().text(), "", "it was not for this one");
    rig.popover().popdown();
    wait_until("the popover to close", || !rig.popover().is_visible());
    rig.settle();
    rig.open(a);

    assert_eq!(rig.entry().text(), "half a wor");
    rig.keys("d");
    assert_eq!(rig.entry().text(), "half a word");

    // Closed by the person, it is forgotten.
    rig.key(Key::Escape);
    wait_until("the popover to close", || !rig.popover().is_visible());
    rig.settle();
    rig.open(a);
    assert_eq!(rig.entry().text(), "");
}

#[gtk::test]
fn a_tag_that_failed_on_one_article_does_not_come_to_the_entry_of_another() {
    let rig = scripted();
    let gate = rig.script().on.add_tag.hold();
    rig.open(article(&rig, sample::PLAIN));
    rig.type_in("one");
    rig.enter();
    wait_until("the question", || gate.waiting() == 1);
    rig.send(Input::Item(Some(article(
        &rig,
        sample::FINISHED_LONG_TITLE,
    ))));
    wait_until("the popover to close", || !rig.popover().is_visible());
    rig.send(Input::Action(Id::EditTags));
    wait_until("the popover", || rig.popover().is_visible());
    rig.settle();

    gate.fail(FacadeError::Offline);
    wait_until("the toast", || !rig.notices.all().is_empty());
    rig.settle();

    assert_eq!(rig.entry().text(), "");
}

#[gtk::test]
fn the_chips_are_there_when_the_article_comes_back_with_the_same_tags() {
    let rig = rig();
    let item = article(&rig, sample::PLAIN);
    rig.open(item);
    rig.wait_for_chips(&["essays"]);

    rig.send(Input::Item(None));
    wait_until("the popover to close", || !rig.popover().is_visible());
    rig.settle();
    rig.open(item);

    rig.wait_for_chips(&["essays"]);
}
