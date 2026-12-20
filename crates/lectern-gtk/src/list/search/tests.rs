// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What a person sees and does when searching the list, one rule per test
//! (TAR-068). Each test names the rule it proves, and was seen to fail when
//! the rule was broken (`plans/TAR-068.md`). The searches are the core's own,
//! on a library in memory; the door is scripted only where a test needs an
//! answer that is held back, that fails, or that is wrong on purpose.

use std::cell::Cell;
use std::sync::Arc;
use std::time::{Duration, Instant};

use lectern_core::facade::events::Articles;
use lectern_core::facade::row::Row;
use lectern_core::facade::{Event, FacadeError};
use lectern_core::library::search::Scope;
use relm4::gtk::prelude::*;
use relm4::{gtk, ComponentController};

use super::super::finding::{Message, PAGE};
use super::super::{Init, Input, List, Output};
use super::PAUSE;
use crate::actions::catalog::Id;
use crate::contract::{Area, ItemId, Services, View, INBOX};
use crate::status::announce;
use crate::testing::display::{press, run_for, start_application, wait_until, Look};
use crate::testing::fixture::{sample, Fixture, Notices};
use crate::testing::scripted::Script;
use crate::testing::widget_inspection::{
    find_all_descendants_by_css_class, find_all_descendants_by_type, find_descendant_by_type,
};
use crate::testing::ComponentTester;

/// The list, in a window, on a scripted door.
struct Shown {
    // The tester goes first: the window is destroyed after the list is.
    tester: ComponentTester<List>,
    window: gtk::Window,
    notices: Notices,
    script: Arc<Script>,
    /// The articles of the library, newest first.
    rows: Vec<Row>,
}

impl Drop for Shown {
    fn drop(&mut self) {
        self.window.destroy();
    }
}

fn open(fixture: Fixture, view: View) -> Shown {
    start_application();
    Look::Light.apply();
    let rows = fixture.rows();
    let (core, script) = fixture.scripted();
    let (toasts, notices) = Notices::collect();
    let tester = ComponentTester::<List>::launch_keeping(
        Init {
            view,
            area: Area::ToRead,
            services: Services { core, toasts },
        },
        fixture,
    );
    let window = gtk::Window::builder()
        .default_width(386)
        .default_height(700)
        .child(tester.widget())
        .build();
    window.present();
    wait_until("the list to be on screen", || window.is_mapped());
    let shown = Shown {
        tester,
        window,
        notices,
        script,
        rows,
    };
    wait_until("the first rows", || {
        !shown.tester.model().listing.held().is_empty()
    });
    shown
}

/// The library of the sample, from Inbox.
fn library() -> Shown {
    open(Fixture::with_library(), INBOX)
}

/// `count` articles, titled "Article N", from Inbox.
fn articles(count: i64) -> Shown {
    let shown = open(Fixture::with_articles(count), INBOX);
    wait_until("the layout", || {
        shown.tester.model().rows.scroll.vadjustment().upper() > 0.0
    });
    shown
}

impl Shown {
    fn entry(&self) -> gtk::SearchEntry {
        find_descendant_by_type::<gtk::SearchEntry>(&self.window).expect("the search entry")
    }

    fn bar(&self) -> gtk::SearchBar {
        self.tester.model().search.widget().clone()
    }

    /// The button of the header that opens and closes the search.
    fn button(&self) -> gtk::ToggleButton {
        self.tester.model().search_button.clone()
    }

    fn on_screen(&self) -> Vec<gtk::Widget> {
        let mut rows = find_all_descendants_by_css_class(&self.window, "list-row");
        rows.retain(gtk::Widget::is_mapped);
        rows.sort_by(|a, b| {
            let y = |widget: &gtk::Widget| {
                widget
                    .compute_bounds(&self.window)
                    .map_or(0.0, |bounds| bounds.y())
            };
            y(a).total_cmp(&y(b))
        });
        rows
    }

    fn titles(&self) -> Vec<String> {
        self.on_screen()
            .iter()
            .filter_map(|row| text(row, "list-title"))
            .collect()
    }

    fn row(&self, title: &str) -> gtk::Widget {
        self.on_screen()
            .into_iter()
            .find(|row| text(row, "list-title").as_deref() == Some(title))
            .unwrap_or_else(|| panic!("no row on screen titled {title:?}: {:?}", self.titles()))
    }

    /// Types `typed` and waits for the results, or for the end of the wait.
    fn type_in(&self, typed: &str) {
        self.entry().set_text(typed);
    }

    fn search_for(&self, typed: &str) {
        self.tester.send_input(Input::Action(Id::Search));
        self.type_in(typed);
        wait_until("the results", || self.showing());
        self.tester.process_events();
    }

    fn showing(&self) -> bool {
        self.tester.model().finding.showing()
    }

    fn held(&self) -> usize {
        self.tester
            .model()
            .finding
            .found
            .as_ref()
            .map_or(0, |found| found.held.len())
    }

    fn outputs(&self) -> Vec<Output> {
        self.tester.process_events();
        std::iter::from_fn(|| self.tester.try_recv_output()).collect()
    }

    fn page(&self) -> String {
        self.tester
            .model()
            .pages
            .visible_child_name()
            .map_or_default(|name| name.to_string())
    }

    fn title(&self) -> String {
        find_descendant_by_type::<adw::WindowTitle>(&self.window)
            .expect("the title")
            .title()
            .to_string()
    }

    fn subtitle(&self) -> String {
        find_descendant_by_type::<adw::WindowTitle>(&self.window)
            .expect("the title")
            .subtitle()
            .to_string()
    }

    fn say(&self, event: Event) {
        self.tester.send_input(Input::Core(event));
        self.tester.process_events();
    }

    fn change_world(&self, edit: impl FnOnce(&mut Vec<Row>)) {
        edit(&mut self.script.world.lock().expect("a lock"));
    }

    fn selected_in_results(&self) -> Option<ItemId> {
        self.tester.model().finding.rows.selected_id()
    }

    fn row_of(&self, title: &str) -> Row {
        self.rows
            .iter()
            .find(|row| row.item.title.as_deref() == Some(title))
            .unwrap_or_else(|| panic!("no article titled {title:?}"))
            .clone()
    }
}

use relm4::adw;

fn text(row: &gtk::Widget, class: &str) -> Option<String> {
    find_all_descendants_by_css_class(row, class)
        .into_iter()
        .find_map(|widget| {
            let label = widget.downcast::<gtk::Label>().ok()?;
            (label.is_visible() && label.is_child_visible()).then(|| label.text().to_string())
        })
}

/// The icons of the marks at the end of a row that are shown.
fn marks(row: &gtk::Widget) -> Vec<String> {
    find_all_descendants_by_css_class(row, "list-mark")
        .into_iter()
        .filter_map(|widget| widget.downcast::<gtk::Image>().ok())
        .filter(WidgetExt::is_visible)
        .filter_map(|image| image.icon_name().map(|name| name.to_string()))
        .collect()
}

/// The icon of the place of a row, when it names one.
fn place_icon(row: &gtk::Widget) -> Option<String> {
    let place = find_all_descendants_by_css_class(row, "search-place")
        .into_iter()
        .find(WidgetExt::is_visible)?;
    find_all_descendants_by_type::<gtk::Image>(&place)
        .first()
        .and_then(|image| image.icon_name().map(|name| name.to_string()))
}

fn tags_of(row: &gtk::Widget) -> Vec<String> {
    find_all_descendants_by_css_class(row, "list-chip")
        .into_iter()
        .chain(find_all_descendants_by_css_class(row, "list-more"))
        .filter_map(|widget| widget.downcast::<gtk::Label>().ok())
        .filter(WidgetExt::is_visible)
        .map(|label| label.text().to_string())
        .collect()
}

fn ms(millis: u64) {
    run_for(Duration::from_millis(millis));
}

// --- The bar ------------------------------------------------------------------

#[gtk::test]
fn the_button_of_the_header_and_the_bar_are_one_switch_and_the_button_has_its_name() {
    let shown = library();
    let (button, bar) = (shown.button(), shown.bar());
    assert!(!bar.is_search_mode() && !button.is_active());

    button.set_active(true);
    assert!(bar.is_search_mode(), "the button opens the bar");

    shown.tester.send_input(Input::Action(Id::Search));
    shown.tester.process_events();
    assert!(!bar.is_search_mode(), "Ctrl+F closes it");
    assert!(!button.is_active(), "and the button follows");

    shown.tester.send_input(Input::Action(Id::Search));
    shown.tester.process_events();
    assert!(bar.is_search_mode() && button.is_active());
    shown.entry().set_text("slow");
    button.set_active(false);
    assert!(!bar.is_search_mode(), "the button closes it");
    shown.tester.process_events();
    assert_eq!(shown.entry().text().as_str(), "", "and what was typed goes");

    let tip = button.tooltip_markup().expect("a tooltip");
    assert!(tip.contains("Search") && tip.contains("Ctrl+F"), "{tip}");
    assert!(gtk::test_accessible_has_property(
        &button,
        gtk::AccessibleProperty::Label
    ));
}

#[gtk::test]
fn the_button_sits_beside_save_in_the_header_and_ctrl_f_gives_the_keyboard_to_the_entry() {
    let shown = library();
    let button = shown.button();
    let header = find_descendant_by_type::<adw::HeaderBar>(&shown.window).expect("the header");
    assert!(
        button.is_ancestor(&header),
        "Search is in the header of the list"
    );

    shown.tester.send_input(Input::Action(Id::Search));
    wait_until("the entry to have the keyboard", || {
        shown.entry().focus_child().is_some() || shown.entry().has_focus()
    });
}

#[gtk::test]
fn the_placeholder_says_what_is_searched() {
    let shown = library();
    shown.tester.process_events();
    assert_eq!(
        shown.entry().placeholder_text().as_deref(),
        Some("Search To Read")
    );

    shown.tester.send_input(Input::Show {
        view: View::Liked,
        name: "Favorites".to_owned(),
    });
    shown.tester.process_events();
    assert_eq!(
        shown.entry().placeholder_text().as_deref(),
        Some("Search Favorites")
    );

    shown.tester.send_input(Input::Show {
        view: INBOX,
        name: "Inbox".to_owned(),
    });
    shown.tester.process_events();
    assert_eq!(
        shown.entry().placeholder_text().as_deref(),
        Some("Search To Read")
    );
}

#[gtk::test]
fn outside_to_read_the_search_button_is_dimmed_and_ctrl_f_does_nothing() {
    let shown = library();
    assert!(shown.button().is_sensitive());

    shown.tester.send_input(Input::Area(Area::Discover));
    shown.tester.send_input(Input::Action(Id::Search));
    shown.tester.process_events();
    assert!(!shown.button().is_sensitive());
    assert!(!shown.bar().is_search_mode());

    shown.tester.send_input(Input::Area(Area::ToRead));
    shown.tester.process_events();
    assert!(shown.button().is_sensitive());
}

// --- The question -------------------------------------------------------------

#[gtk::test]
fn typing_waits_for_a_pause_and_asks_once_for_what_was_typed() {
    let shown = library();
    shown.tester.send_input(Input::Action(Id::Search));
    shown.tester.process_events();

    for typed in ["s", "sl", "slo"] {
        shown.type_in(typed);
        ms(PAUSE / 5);
    }
    assert_eq!(
        shown.script.on.search.times(),
        0,
        "the typing has not stopped"
    );
    wait_until("the question", || shown.script.on.search.times() > 0);
    ms(PAUSE);

    assert_eq!(shown.script.on.search.times(), 1, "one question, not three");
    assert_eq!(
        shown.script.on.search.last_asked(),
        Some((Scope::Library, "slo".to_owned()))
    );
}

#[gtk::test]
fn from_inbox_the_question_is_the_whole_library_and_elsewhere_the_section() {
    let shown = library();
    shown.search_for("slow");
    assert_eq!(
        shown.script.on.search.last_asked(),
        Some((Scope::Library, "slow".to_owned()))
    );

    let favorites = open(Fixture::with_library(), View::Liked);
    favorites.search_for("guide");
    assert_eq!(
        favorites.script.on.search.last_asked(),
        Some((Scope::Section(View::Liked), "guide".to_owned()))
    );
}

#[gtk::test]
fn a_new_question_drops_the_old_one_so_that_the_core_stops_it() {
    let shown = library();
    let gate = shown.script.on.search.hold();
    shown.tester.send_input(Input::Action(Id::Search));
    shown.type_in("slow");
    wait_until("the first question to wait", || gate.waiting() == 1);

    shown.type_in("slow train");
    wait_until("the old question to be dropped", || gate.dropped() == 1);
    wait_until("the last one to be the only one wanted", || {
        gate.arrived() == 2 && gate.waiting() == 1
    });
}

/// What the core answers to a search, to hand to a scripted door.
fn found(fixture: &Fixture, scope: Scope, typed: &str) -> lectern_core::facade::answer::Search {
    fixture
        .run(fixture.core().search(scope, typed.to_owned()))
        .expect("an answer")
        .expect("a search")
}

#[gtk::test]
fn only_the_answer_of_the_last_question_counts_and_a_late_one_is_dropped() {
    let fixture = Fixture::with_library();
    let (slow, river) = (
        found(&fixture, Scope::Library, "slow"),
        found(&fixture, Scope::Library, "river"),
    );
    let shown = open(fixture, INBOX);
    let gate = shown.script.on.search.hold();
    shown.tester.send_input(Input::Action(Id::Search));
    shown.type_in("slow");
    wait_until("the first question", || gate.waiting() == 1);
    shown.type_in("river");
    wait_until("the first to be dropped", || gate.dropped() == 1);
    wait_until("the second question", || gate.waiting() == 1);

    // The first one comes, late, as the core's would if it had not been
    // stopped in time: the screen's ticket for it is old.
    let old = shown.tester.model().finding.latest.ask();
    let newer = shown.tester.model().finding.latest.ask();
    shown
        .tester
        .send_input(Input::Finding(Message::Answered(old, Ok(Some(slow)))));
    shown.tester.process_events();
    assert!(!shown.showing(), "an old answer shows nothing");
    ms(100);
    assert_eq!(
        shown.script.on.search_page.times(),
        0,
        "and its first page is not asked for"
    );

    // The answer that counts.
    shown
        .tester
        .send_input(Input::Finding(Message::Answered(newer, Ok(Some(river)))));
    wait_until("the results", || shown.showing());
    wait_until("the river", || shown.titles() == [sample::PLAIN]);
}

#[gtk::test]
fn a_replaced_search_that_answers_nothing_is_no_results_and_no_empty_list() {
    let shown = library();
    let before = shown.titles();
    shown.script.on.search.answer(None);
    shown.tester.send_input(Input::Action(Id::Search));
    shown.type_in("slow");
    wait_until("the question to be answered", || {
        shown.script.on.search.times() == 1 && shown.tester.model().finding.asking.is_none()
    });
    shown.tester.process_events();

    assert!(!shown.showing());
    assert_eq!(shown.page(), "rows");
    assert_eq!(shown.titles(), before);
}

#[gtk::test]
fn a_text_with_no_word_in_it_leaves_the_section_on_screen_and_says_nothing_of_results() {
    let shown = library();
    let before = shown.titles();
    shown.tester.send_input(Input::Action(Id::Search));
    shown.type_in("?!");
    wait_until("the question to be answered", || {
        shown.script.on.search.times() == 1 && shown.tester.model().finding.asking.is_none()
    });
    shown.tester.process_events();

    assert!(!shown.showing());
    assert_eq!(shown.page(), "rows", "the section, not an empty list");
    assert_eq!(shown.titles(), before);
    assert_eq!(shown.title(), "Inbox");
    assert!(announce::said().is_empty(), "no results were announced");
}

#[gtk::test]
fn blanks_are_no_search_and_a_text_that_loses_its_words_gives_the_section_back() {
    let shown = library();
    shown.tester.send_input(Input::Action(Id::Search));
    shown.type_in("   ");
    ms(PAUSE * 2);
    assert_eq!(shown.script.on.search.times(), 0, "nothing to look for");

    shown.type_in("slow");
    wait_until("the results", || shown.showing());
    shown.type_in("slow ?!");
    wait_until("the results to go on", || {
        shown.script.on.search.times() == 2
    });
    wait_until("two results", || shown.titles().len() == 2);

    // The words go: what is left has nothing to look for, so the section is
    // what the pane shows again, not an empty list of results.
    shown.type_in("?!");
    wait_until("the section", || shown.page() == "rows");
    assert!(!shown.showing());
    assert_eq!(shown.title(), "Inbox");
}

#[gtk::test]
fn the_first_page_of_a_question_that_was_replaced_is_not_installed() {
    let shown = library();
    let gate = shown.script.on.search_page.hold();
    shown.tester.send_input(Input::Action(Id::Search));
    shown.type_in("river");
    wait_until("the first page on its way", || gate.waiting() == 1);

    // A page of an older question comes late, as it would if nothing had
    // stopped it: the tickets of the screen say it is old.
    let stale = shown.tester.model().finding.latest.ask();
    let _newer = shown.tester.model().finding.latest.ask();
    let rows = vec![shown.row_of(sample::PLAIN)];
    shown
        .tester
        .send_input(Input::Finding(Message::First(stale, Ok(rows))));
    shown.tester.process_events();
    ms(100);

    assert!(!shown.showing(), "an old page shows nothing");
}

#[gtk::test]
fn a_page_of_the_old_results_that_comes_after_a_new_question_is_dropped() {
    let shown = many(120);
    assert_eq!(shown.held(), PAGE);
    let page = shown.tester.model().finding.pages.ask();

    // A new question: the pages that were on their way are not wanted. Its
    // answer, the 32 articles that have "article 1" in their titles, replaces
    // the 50 that were on screen when the machine is quick, or some moments
    // later: the test waits for it, so that what it counts is the same in
    // both.
    shown.type_in("article 1");
    let wanted = shown
        .rows
        .iter()
        .filter(|row| {
            row.item
                .title
                .as_deref()
                .is_some_and(|title| title.contains("Article 1"))
        })
        .count();
    assert!(wanted > 0 && wanted < PAGE, "{wanted}");
    wait_until("the answer to the new question", || {
        shown.held() == wanted && shown.script.on.search.times() == 2
    });
    let rows = shown.rows.iter().skip(50).take(50).cloned().collect();
    shown
        .tester
        .send_input(Input::Finding(Message::Page(page, 50, Ok(rows))));
    shown.tester.process_events();

    assert_eq!(shown.held(), wanted, "what is on screen is not added to");
}

#[gtk::test]
fn an_article_that_comes_in_two_pages_is_shown_once() {
    let shown = articles(120);
    let rows = shown.rows.clone();
    // The second page begins one article early, as when one was added.
    shown
        .script
        .on
        .search_page
        .answer_with(move |(_, start, limit)| {
            let from = if *start == 0 { 0 } else { start - 1 };
            Ok(rows.iter().skip(from).take(*limit).cloned().collect())
        });
    shown.search_for("article");
    wait_until("the first page", || shown.held() == PAGE);
    shown.tester.send_input(Input::Finding(Message::More));
    wait_until("the second page", || {
        shown.script.on.search_page.times() >= 2 && shown.held() > PAGE
    });
    ms(100);

    assert_eq!(shown.held(), 2 * PAGE - 1, "49 are new");
    let tester = shown.tester.model();
    let ids: Vec<_> = tester
        .finding
        .found
        .as_ref()
        .expect("results")
        .held
        .iter()
        .map(|row| row.item.id)
        .collect();
    let mut once = ids.clone();
    once.sort();
    once.dedup();
    assert_eq!(once.len(), ids.len());
}

#[gtk::test]
fn a_search_asked_outside_to_read_is_not_asked() {
    let shown = library();
    shown.tester.send_input(Input::Area(Area::Discover));
    shown.tester.send_input(Input::Query("slow".to_owned()));
    shown.tester.process_events();
    ms(100);

    assert_eq!(shown.script.on.search.times(), 0);
}

#[gtk::test]
fn an_article_that_leaves_is_not_asked_for_after_the_one_in_flight() {
    let shown = library();
    shown.search_for("slow");
    wait_until("the two rows", || shown.titles().len() == 2);
    let (plain, other) = (
        shown.row_of(sample::PLAIN).item.id,
        shown.row_of(sample::IN_THE_WORK_FOLDER).item.id,
    );
    // The section asks about the same articles, so two questions come.
    let gate = shown.script.on.rows.hold();
    shown.say(Event::Articles(Articles::Changed { items: vec![plain] }));
    wait_until("the questions", || gate.waiting() == 2);
    // Another one changes, and leaves, while the questions are out.
    shown.say(Event::Articles(Articles::Changed { items: vec![other] }));
    shown.say(Event::Articles(Articles::Removed { items: vec![other] }));
    let row = shown.row_of(sample::PLAIN);
    gate.answer(vec![row.clone()]);
    gate.answer(vec![row]);
    ms(150);

    let asked = shown.script.on.rows.asked();
    assert!(
        asked.iter().all(|items| !items.contains(&other)),
        "nothing is asked of what left: {asked:?}"
    );
}

#[gtk::test]
fn the_error_of_a_question_about_rows_that_a_new_search_made_old_is_not_told() {
    let shown = library();
    shown.search_for("slow");
    wait_until("the two rows", || shown.titles().len() == 2);
    let plain = shown.row_of(sample::PLAIN).item.id;
    let gate = shown.script.on.rows.hold();
    shown.say(Event::Articles(Articles::Changed { items: vec![plain] }));
    wait_until("the questions", || gate.waiting() == 2);

    // Another search takes the place of these results: what was asked of the
    // old ones is no news.
    shown.type_in("river");
    wait_until("the other results", || {
        shown.script.on.search.times() == 2 && shown.titles() == [sample::PLAIN]
    });
    // The first question is the one of the results.
    gate.fail(FacadeError::Closed);
    gate.answer(vec![shown.row_of(sample::PLAIN)]);
    ms(150);

    assert!(shown.notices.all().is_empty(), "{:?}", shown.notices.all());
}

// --- The results ----------------------------------------------------------------

#[gtk::test]
fn the_results_take_the_pane_under_the_title_search_results_with_their_count() {
    let shown = library();
    shown.search_for("slow");
    wait_until("the two rows", || shown.titles().len() == 2);

    assert_eq!(shown.page(), "results");
    assert_eq!(shown.title(), "Search Results");
    assert_eq!(shown.subtitle(), "2 articles");
    let mut titles = shown.titles();
    titles.sort();
    assert_eq!(titles, [sample::IN_THE_WORK_FOLDER, sample::PLAIN]);
}

#[gtk::test]
fn a_result_outside_inbox_names_its_place_at_the_end_of_its_row_and_shows_one_tag() {
    let fixture = Fixture::with_library();
    // Two tags on the article in the folder: a row that names its place
    // names one of them and counts the other.
    let work = fixture.row(sample::IN_THE_WORK_FOLDER).item.id;
    for name in ["alpha", "beta"] {
        let name = lectern_core::facade::input::Name::new(name).expect("a name");
        fixture
            .run(fixture.core().add_tag(work, name))
            .expect("a tag");
    }
    let shown = open(fixture, INBOX);
    shown.search_for("slow");
    wait_until("the two rows", || shown.titles().len() == 2);

    let in_inbox = shown.row(sample::PLAIN);
    assert_eq!(place_icon(&in_inbox), None, "Inbox says nothing");
    assert!(text(&in_inbox, "search-place-name").is_none());
    assert_eq!(tags_of(&in_inbox), ["essays"]);

    let in_work = shown.row(sample::IN_THE_WORK_FOLDER);
    assert_eq!(place_icon(&in_work).as_deref(), Some("folder-symbolic"));
    assert_eq!(text(&in_work, "search-place-name").as_deref(), Some("Work"));
    assert_eq!(tags_of(&in_work), ["alpha", "+1"], "one tag and the rest");
}

#[gtk::test]
fn an_archived_result_names_the_archive_and_does_not_say_archived_twice() {
    let shown = library();
    shown.search_for("jerry");
    wait_until("the row", || shown.titles().len() == 1);

    let row = shown.row(sample::ARCHIVED_FAVORITE_ONLY_HERE);
    assert_eq!(place_icon(&row).as_deref(), Some("box-symbolic"));
    assert_eq!(
        text(&row, "search-place-name").as_deref(),
        Some("Archive"),
        "the Archive's icon and its name"
    );
    assert!(
        !marks(&row).contains(&"box-symbolic".to_owned()),
        "the mark of an archived article is the place here: {:?}",
        marks(&row)
    );
}

#[gtk::test]
fn from_another_section_the_rows_name_no_place_and_keep_their_marks() {
    let shown = open(Fixture::with_library(), View::Liked);
    shown.search_for("jerry");
    wait_until("the row", || shown.titles().len() == 1);

    let row = shown.row(sample::ARCHIVED_FAVORITE_ONLY_HERE);
    assert_eq!(place_icon(&row), None);
    assert!(
        marks(&row).contains(&"box-symbolic".to_owned()),
        "the Archive's icon alone, with its tooltip, as in the section: {:?}",
        marks(&row)
    );
    assert_eq!(shown.title(), "Search Results");
}

#[gtk::test]
fn no_results_says_what_to_try_and_from_another_section_where_to_look() {
    let shown = library();
    shown.search_for("zzzxyzzy");
    wait_until("the empty page", || {
        find_all_descendants_by_type::<adw::StatusPage>(&shown.window)
            .iter()
            .any(|page| page.is_mapped() && page.title() == "No Results Found")
    });
    let page = find_all_descendants_by_type::<adw::StatusPage>(&shown.window)
        .into_iter()
        .find(WidgetExt::is_mapped)
        .expect("the page");
    assert_eq!(
        page.description().as_deref().unwrap_or_default(),
        "Try a different search."
    );
    assert_eq!(page.icon_name().as_deref(), Some("edit-find-symbolic"));
    assert_eq!(shown.title(), "Search Results");
    assert_eq!(shown.subtitle(), "");

    let favorites = open(Fixture::with_library(), View::Liked);
    favorites.search_for("zzzxyzzy");
    wait_until("the empty page", || {
        find_all_descendants_by_type::<adw::StatusPage>(&favorites.window)
            .iter()
            .any(|page| page.is_mapped() && page.title() == "No Results Found")
    });
    let page = find_all_descendants_by_type::<adw::StatusPage>(&favorites.window)
        .into_iter()
        .find(WidgetExt::is_mapped)
        .expect("the page");
    assert_eq!(
        page.description().as_deref().unwrap_or_default(),
        "Try a different search, or look in all of To Read from Inbox."
    );
}

#[gtk::test]
fn a_screen_reader_hears_how_many_results_came_once_for_each_search() {
    let shown = library();
    shown.tester.send_input(Input::Action(Id::Search));
    // Letters typed one after the other are one search.
    for typed in ["s", "sl", "slo", "slow"] {
        shown.type_in(typed);
    }
    wait_until("the results", || shown.showing());
    shown.tester.process_events();
    assert_eq!(
        announce::said()
            .iter()
            .map(|(words, _)| words.clone())
            .collect::<Vec<_>>(),
        ["2 results"]
    );

    shown.type_in("zzzxyzzy");
    wait_until("the second search", || announce::said().len() == 2);
    assert_eq!(announce::said()[1].0, "No results");
}

#[gtk::test]
fn a_failed_search_is_told_and_what_was_on_screen_stays() {
    let shown = library();
    let before = shown.titles();
    shown.script.on.search.fail(FacadeError::Closed);
    shown.tester.send_input(Input::Action(Id::Search));
    shown.type_in("slow");
    shown.notices.wait_for(1);

    assert!(!shown.showing());
    assert_eq!(shown.page(), "rows");
    assert_eq!(shown.titles(), before);
}

// --- The pages ----------------------------------------------------------------

/// A library of `count` articles all called "Article N", searched for "article".
fn many(count: i64) -> Shown {
    let shown = articles(count);
    shown.search_for("article");
    wait_until("the first page", || shown.held() > 0);
    shown
}

#[gtk::test]
fn the_results_come_a_page_at_a_time_as_the_person_goes_down_and_end_where_the_count_ends() {
    let shown = many(120);
    assert_eq!(shown.held(), PAGE, "a page, not the 120");
    assert_eq!(shown.subtitle(), "120 articles");
    assert_eq!(shown.script.on.search_page.times(), 1);
    assert_eq!(
        shown.titles()[0],
        "Article 120",
        "the best first, the newer first among equals"
    );

    // Down to the end of what is held: the next page is asked for once.
    let adjustment = shown.tester.model().finding.rows.scroll.vadjustment();
    wait_until("the layout", || adjustment.upper() > adjustment.page_size());
    while shown.held() < 120 {
        adjustment.set_value(adjustment.upper());
        ms(20);
    }
    assert_eq!(shown.script.on.search_page.times(), 3);
    let starts: Vec<usize> = shown
        .script
        .on
        .search_page
        .asked()
        .iter()
        .map(|(_, start, _)| *start)
        .collect();
    assert_eq!(starts, [0, 50, 100]);
    ms(100);
    assert_eq!(shown.script.on.search_page.times(), 3, "the results ended");
}

#[gtk::test]
fn a_short_page_is_not_the_end_of_the_results_the_count_is() {
    let shown = articles(120);
    // Every third article left since the search: each page is short.
    let rows = shown.rows.clone();
    shown
        .script
        .on
        .search_page
        .answer_with(move |(_, start, limit)| {
            Ok(rows
                .iter()
                .skip(*start)
                .take(*limit)
                .filter(|row| row.item.id.0 % 3 != 0)
                .cloned()
                .collect())
        });
    shown.search_for("article");
    wait_until("the first page", || shown.held() > 0);
    assert!(
        shown.held() < PAGE,
        "the first page is short: {}",
        shown.held()
    );

    shown.tester.send_input(Input::Finding(Message::End));
    wait_until("every page", || {
        shown
            .tester
            .model()
            .finding
            .found
            .as_ref()
            .is_some_and(|found| found.next >= found.total)
            && shown.tester.model().finding.paging.is_none()
    });
    assert_eq!(shown.held(), 80, "120 and the 40 that left");
    assert_eq!(shown.script.on.search_page.times(), 3);
}

#[gtk::test]
fn an_empty_page_in_the_middle_of_the_results_asks_for_the_next_one_by_itself() {
    let shown = articles(120);
    let rows = shown.rows.clone();
    // Not one article of the first page is there any more.
    shown
        .script
        .on
        .search_page
        .answer_with(move |(_, start, limit)| {
            Ok(if *start == 0 {
                Vec::new()
            } else {
                rows.iter().skip(*start).take(*limit).cloned().collect()
            })
        });
    shown.search_for("article");
    wait_until("rows from the second page", || shown.held() > 0);

    assert_eq!(shown.held(), 50, "the second page came by itself");
    assert_eq!(shown.script.on.search_page.times(), 2);
}

#[gtk::test]
fn a_later_page_with_nothing_new_asks_for_the_next_by_itself() {
    let shown = articles(120);
    let rows = shown.rows.clone();
    shown
        .script
        .on
        .search_page
        .answer_with(move |(_, start, limit)| {
            Ok(if *start == PAGE {
                Vec::new()
            } else {
                rows.iter().skip(*start).take(*limit).cloned().collect()
            })
        });
    shown.search_for("article");
    wait_until("the first page", || shown.held() == PAGE);
    shown.tester.send_input(Input::Finding(Message::More));
    wait_until("the third page", || shown.held() == 70);

    assert_eq!(shown.script.on.search_page.times(), 3);
}

#[gtk::test]
fn j_k_and_end_go_through_the_results_and_wait_for_the_page_that_has_the_next_one() {
    let shown = many(120);
    let titles = |at: usize| shown.row_of(&format!("Article {}", 120 - at)).item.id;

    shown.tester.send_input(Input::Action(Id::NextItem));
    wait_until("the first result", || {
        shown.selected_in_results() == Some(titles(0))
    });
    shown.tester.send_input(Input::Action(Id::NextItem));
    wait_until("the second", || {
        shown.selected_in_results() == Some(titles(1))
    });
    shown.tester.send_input(Input::Action(Id::PreviousItem));
    wait_until("the first again", || {
        shown.selected_in_results() == Some(titles(0))
    });

    // J on the last row held: the next page comes, and the choice goes on.
    shown.tester.send_input(Input::Finding(Message::End));
    wait_until("the last result", || {
        shown.selected_in_results() == Some(shown.row_of("Article 1").item.id)
    });
    assert_eq!(shown.held(), 120);
    let told = shown.outputs();
    assert!(
        matches!(told.last(), Some(Output::Selected(Some(open))) if open.id == ItemId(1)),
        "the window is told of the last: {told:?}"
    );
}

// --- The core speaking in the middle of a search --------------------------------

#[gtk::test]
fn the_core_speaking_updates_the_row_that_changed_in_place_and_takes_out_the_deleted_one() {
    let shown = library();
    shown.search_for("slow");
    wait_until("the two rows", || shown.titles().len() == 2);
    let (plain, work) = (
        shown.row_of(sample::PLAIN).item.id,
        shown.row_of(sample::IN_THE_WORK_FOLDER).item.id,
    );
    let before = shown.titles();
    let at = before
        .iter()
        .position(|title| title == sample::PLAIN)
        .expect("a row");

    // The row that the person has chosen is the one that changes under them.
    shown.tester.send_input(Input::Select(plain));
    shown.tester.process_events();
    assert_eq!(shown.selected_in_results(), Some(plain));
    shown.outputs();

    shown.change_world(|world| {
        for row in world.iter_mut().filter(|row| row.item.id == plain) {
            row.item.title = Some("The slow river, revised".to_owned());
            row.item.liked = true;
        }
    });
    shown.say(Event::Articles(Articles::Changed { items: vec![plain] }));
    wait_until("the new title, where the old one was", || {
        shown.titles().get(at).map(String::as_str) == Some("The slow river, revised")
    });
    assert_eq!(shown.selected_in_results(), Some(plain), "the choice stays");
    let told = shown.outputs();
    assert!(
        matches!(told.as_slice(), [Output::Updated(open)] if open.id == plain && open.liked),
        "the reader keeps its place and learns the news: {told:?}"
    );

    shown.say(Event::Articles(Articles::Removed { items: vec![work] }));
    wait_until("one row", || shown.titles().len() == 1);
    assert_eq!(shown.subtitle(), "1 article");

    assert_eq!(shown.script.on.search.times(), 1, "no search again");
    assert_eq!(shown.script.on.search_page.times(), 1);
}

#[gtk::test]
fn a_result_that_moves_says_its_new_place_and_a_reload_or_a_new_article_changes_nothing() {
    let shown = library();
    shown.search_for("slow");
    wait_until("the two rows", || shown.titles().len() == 2);
    let work = shown.row_of(sample::IN_THE_WORK_FOLDER).item.id;
    assert_eq!(
        text(&shown.row(sample::IN_THE_WORK_FOLDER), "search-place-name").as_deref(),
        Some("Work")
    );

    // Archived on the phone: the row stays, and says where it is now.
    shown.change_world(|world| {
        for row in world.iter_mut().filter(|row| row.item.id == work) {
            row.item.folder_id = None;
            row.folder = None;
            row.item.archived = true;
        }
    });
    shown.say(Event::Articles(Articles::Changed { items: vec![work] }));
    wait_until("the Archive", || {
        text(&shown.row(sample::IN_THE_WORK_FOLDER), "search-place-name").as_deref()
            == Some("Archive")
    });

    // What the core says without naming an article is not read here.
    let titles = shown.titles();
    let asked = shown.script.on.rows.times();
    shown.say(Event::Reload);
    shown.say(Event::Articles(Articles::Unknown));
    ms(100);
    assert_eq!(shown.titles(), titles);
    assert_eq!(shown.script.on.rows.times(), asked, "no row asked again");
    assert_eq!(shown.script.on.search_page.times(), 1);
    assert_eq!(shown.script.on.search.times(), 1);
}

#[gtk::test]
fn a_page_that_was_read_before_an_article_was_deleted_does_not_bring_it_back() {
    let shown = articles(120);
    shown.search_for("article");
    wait_until("the first page", || shown.held() == PAGE);
    let gate = shown.script.on.search_page.hold();
    shown.tester.send_input(Input::Finding(Message::More));
    wait_until("the page on its way", || gate.waiting() == 1);

    let gone = shown.row_of("Article 60").item.id;
    shown.say(Event::Articles(Articles::Removed { items: vec![gone] }));
    let rows = shown.rows.clone();
    assert!(gate.answer(rows.iter().skip(PAGE).take(PAGE).cloned().collect()));
    wait_until("the page", || shown.held() == 2 * PAGE - 1);

    assert!(
        !shown.titles().iter().any(|title| title == "Article 60"),
        "it is gone, not shown"
    );
}

#[gtk::test]
fn only_the_results_that_are_held_are_asked_for_again_when_the_core_says_they_changed() {
    let shown = library();
    shown.search_for("slow");
    wait_until("the two rows", || shown.titles().len() == 2);
    let (plain, other) = (
        shown.row_of(sample::PLAIN).item.id,
        shown.row_of(sample::FAVORITE_ON_THE_WAY).item.id,
    );

    shown.say(Event::Articles(Articles::Changed {
        items: vec![plain, other],
    }));
    wait_until("the question", || shown.script.on.rows.times() >= 2);

    let asked = shown.script.on.rows.asked();
    assert!(
        asked.contains(&vec![plain]),
        "the results ask for what they hold: {asked:?}"
    );
}

#[gtk::test]
fn an_article_open_in_the_section_that_changed_during_the_search_is_told_when_it_ends() {
    let shown = library();
    let other = shown.row_of(sample::FAVORITE_ON_THE_WAY).item.id;
    shown.tester.send_input(Input::Select(other));
    shown.tester.process_events();
    shown.outputs();

    shown.search_for("slow");
    wait_until("the two rows", || shown.titles().len() == 2);
    shown.change_world(|world| {
        for row in world.iter_mut().filter(|row| row.item.id == other) {
            row.item.liked = false;
        }
    });
    shown.say(Event::Articles(Articles::Changed { items: vec![other] }));
    ms(100);
    assert!(shown
        .outputs()
        .iter()
        .all(|output| !matches!(output, Output::Updated(_))));

    shown.tester.send_input(Input::Action(Id::Search));
    wait_until("the section", || shown.page() == "rows");
    let told = shown.outputs();
    assert!(
        told.iter().any(
            |output| matches!(output, Output::Updated(open) if open.id == other && !open.liked)
        ),
        "{told:?}"
    );
}

#[gtk::test]
fn the_results_say_only_in_lectern_when_an_account_is_connected_as_the_section_does() {
    use lectern_core::facade::state::{Account, Status, Token};
    let shown = library();
    shown.search_for("garden");
    wait_until("the row", || shown.titles().len() == 1);
    assert!(!marks(&shown.row(sample::ONLY_HERE_IN_A_FOLDER))
        .contains(&"cloud-disabled-symbolic".to_owned()));

    shown.say(Event::Status(Status {
        account: Account::Connected {
            username: None,
            sync: true,
            last_sync: None,
            token: Token::Working,
        },
        ..Status::nothing()
    }));
    wait_until("the cloud", || {
        marks(&shown.row(sample::ONLY_HERE_IN_A_FOLDER))
            .contains(&"cloud-disabled-symbolic".to_owned())
    });
}

// --- What the window is told -----------------------------------------------------

#[gtk::test]
fn a_result_that_is_dragged_says_which_article_it_is_and_then_that_it_ended() {
    let shown = library();
    shown.search_for("slow");
    wait_until("the two rows", || shown.titles().len() == 2);
    let work = shown.row_of(sample::IN_THE_WORK_FOLDER).item.id;
    let at = shown
        .titles()
        .iter()
        .position(|title| title == sample::IN_THE_WORK_FOLDER)
        .expect("a row");
    let source = shown.on_screen()[at]
        .observe_controllers()
        .into_iter()
        .flatten()
        .find_map(|controller| controller.downcast::<gtk::DragSource>().ok())
        .expect("a drag source on the result");
    shown.outputs();

    let no_drag = None::<gtk::gdk::Drag>;
    source.emit_by_name::<()>("drag-begin", &[&no_drag]);
    let began = shown.outputs();
    source.emit_by_name::<()>("drag-end", &[&no_drag, &false]);
    let ended = shown.outputs();

    assert!(
        matches!(began.as_slice(), [Output::Dragging(Some(item))] if *item == work),
        "{began:?}"
    );
    assert!(
        matches!(ended.as_slice(), [Output::Dragging(None)]),
        "{ended:?}"
    );
}

#[gtk::test]
fn choosing_a_result_opens_it_and_does_not_leave_the_search() {
    let shown = library();
    shown.search_for("slow");
    wait_until("the two rows", || shown.titles().len() == 2);
    shown.outputs();
    let work = shown.row_of(sample::IN_THE_WORK_FOLDER).item.id;
    let at = shown
        .titles()
        .iter()
        .position(|title| title == sample::IN_THE_WORK_FOLDER)
        .expect("a row");

    shown.tester.model().finding.rows.choose(at);
    shown.tester.process_events();
    shown.tester.send_input(Input::Finding(Message::Activate(
        u32::try_from(at).expect("a position"),
    )));
    let told = shown.outputs();

    assert!(
        matches!(told.as_slice(),
            [Output::Selected(Some(open)), Output::Activated(id)]
                if open.id == work && *id == work),
        "{told:?}"
    );
    assert!(shown.showing() && shown.bar().is_search_mode());
    assert_eq!(
        shown.selected_in_results(),
        Some(work),
        "the row stays chosen"
    );
    assert_eq!(shown.title(), "Search Results");
}

#[gtk::test]
fn the_window_is_told_of_what_was_chosen_among_the_results_and_it_stays_open_when_they_end() {
    let shown = library();
    let (plain, work) = (
        shown.row_of(sample::PLAIN).item.id,
        shown.row_of(sample::IN_THE_WORK_FOLDER).item.id,
    );
    shown.tester.send_input(Input::Select(plain));
    shown.tester.process_events();
    assert!(
        matches!(shown.outputs().last(), Some(Output::Selected(Some(open))) if open.id == plain)
    );

    shown.search_for("slow");
    wait_until("the two rows", || shown.titles().len() == 2);
    assert_eq!(
        shown.selected_in_results(),
        Some(plain),
        "the article that is open is chosen among the results"
    );
    let told = shown.outputs();
    assert!(
        told.iter()
            .all(|output| !matches!(output, Output::Selected(_))),
        "nothing is told: the reader shows it already: {told:?}"
    );

    let at = shown
        .titles()
        .iter()
        .position(|title| title == sample::IN_THE_WORK_FOLDER)
        .expect("a row");
    shown.tester.model().finding.rows.choose(at);
    shown.tester.process_events();
    let told = shown.outputs();
    assert!(
        matches!(told.as_slice(), [Output::Selected(Some(open))] if open.id == work),
        "{told:?}"
    );

    // The search ends: what is being read stays, and since it is not one of
    // the section's rows, none is marked. J goes on from the one that was.
    shown.entry().grab_focus();
    shown.tester.send_input(Input::Action(Id::Search));
    wait_until("the section", || shown.page() == "rows");
    ms(100);
    let told = shown.outputs();
    assert!(
        told.iter()
            .all(|output| !matches!(output, Output::Selected(_))),
        "{told:?}"
    );
    assert_eq!(shown.tester.model().rows.selected_id(), None);
    shown.tester.send_input(Input::Action(Id::NextItem));
    let told = shown.outputs();
    assert!(
        matches!(told.as_slice(), [Output::Selected(Some(open))] if open.id == plain),
        "{told:?}"
    );
}

#[gtk::test]
fn the_article_that_leaves_the_section_during_a_search_stays_open_when_it_ends() {
    let shown = library();
    let plain = shown.row_of(sample::PLAIN).item.id;
    shown.tester.send_input(Input::Select(plain));
    shown.tester.process_events();
    shown.outputs();

    shown.search_for("slow");
    wait_until("the two rows", || shown.titles().len() == 2);
    // Archived on the phone while the person searches: the section moves its
    // choice to the next row, and the reader goes on with the article.
    shown.change_world(|world| {
        for row in world.iter_mut().filter(|row| row.item.id == plain) {
            row.item.archived = true;
        }
    });
    shown.say(Event::Articles(Articles::Changed { items: vec![plain] }));
    ms(100);
    let told = shown.outputs();
    assert!(
        told.iter()
            .all(|output| !matches!(output, Output::Selected(_))),
        "{told:?}"
    );

    shown.tester.send_input(Input::Action(Id::Search));
    wait_until("the section", || shown.page() == "rows");
    ms(100);
    let told = shown.outputs();
    assert!(
        told.iter()
            .all(|output| !matches!(output, Output::Selected(_))),
        "{told:?}"
    );
}

// --- The keyboard and the news (what TAR-067 settled for the list) ---------------

impl Shown {
    /// Whether the keyboard is in the search entry.
    fn typing(&self) -> bool {
        let entry = self.entry();
        self.window
            .upcast_ref::<gtk::Root>()
            .focus()
            .is_some_and(|now| now == *entry.upcast_ref::<gtk::Widget>() || now.is_ancestor(&entry))
    }

    /// The panes side by side: the list, and a button that stands for the page.
    fn beside_a_page(&self) -> gtk::Button {
        let page = gtk::Button::with_label("the page");
        let panes = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        self.window.set_child(None::<&gtk::Widget>);
        panes.append(self.tester.widget());
        panes.append(&page);
        self.window.set_child(Some(&panes));
        ms(150);
        page
    }
}

#[gtk::test]
fn what_the_core_says_right_after_a_choice_among_the_results_does_not_take_the_choice_back() {
    let shown = library();
    shown.search_for("slow");
    wait_until("the two rows", || shown.titles().len() == 2);
    let second = shown.tester.model().finding.rows.id_at(1).expect("a row");
    shown.outputs();

    // In one go: the news of the core is waiting when the view chooses the
    // second result, and says that it left. The window is told of the choice
    // first, and then of what became of it.
    shown
        .tester
        .send_input(Input::Core(Event::Articles(Articles::Removed {
            items: vec![second],
        })));
    shown.tester.model().finding.rows.choose(1);
    shown.tester.process_events();
    ms(100);

    let told = shown.outputs();
    assert!(
        matches!(told.first(), Some(Output::Selected(Some(open))) if open.id == second),
        "the choice is told before the news is heard: {told:?}"
    );
}

#[gtk::test]
fn a_page_of_the_results_that_failed_is_asked_again_by_a_key_and_not_by_itself() {
    let shown = articles(120);
    shown.search_for("article");
    wait_until("the first page", || shown.held() == PAGE);
    shown.script.on.search_page.fail(FacadeError::Closed);
    shown.tester.send_input(Input::Finding(Message::More));
    shown.notices.wait_for(1);

    // Near the end again: not asked by itself.
    shown.tester.send_input(Input::Finding(Message::More));
    ms(150);
    assert_eq!(shown.script.on.search_page.times(), 2);

    // The person asks, with J on the last result held: the page comes, and
    // what failed is over, so the next one is asked for by itself.
    shown.script.on.search_page.unscript();
    shown.tester.model().finding.rows.select(PAGE - 1, true);
    shown.tester.send_input(Input::Action(Id::NextItem));
    wait_until("the second page", || shown.held() == 2 * PAGE);
    shown.tester.send_input(Input::Finding(Message::More));
    wait_until("the third", || shown.held() == 120);
    assert_eq!(shown.script.on.search_page.times(), 4);
}

#[gtk::test]
fn j_in_the_article_goes_to_the_next_result_and_leaves_the_keyboard_in_the_page() {
    let shown = library();
    let page = shown.beside_a_page();
    shown.search_for("slow");
    wait_until("the two rows", || shown.titles().len() == 2);
    let second = shown.tester.model().finding.rows.id_at(1).expect("a row");
    shown.tester.model().finding.rows.select(0, true);
    assert!(page.grab_focus());

    shown.tester.send_input(Input::Action(Id::NextItem));

    wait_until("the next", || shown.selected_in_results() == Some(second));
    ms(100);
    assert!(page.has_focus(), "Space goes on scrolling the article");
}

#[gtk::test]
fn j_with_the_keyboard_in_the_entry_chooses_and_leaves_it_there() {
    let shown = library();
    shown.search_for("slow");
    wait_until("the two rows", || shown.titles().len() == 2);
    let second = shown.tester.model().finding.rows.id_at(1).expect("a row");
    shown.tester.model().finding.rows.select(0, true);
    shown.entry().grab_focus();
    assert!(shown.typing());

    shown.tester.send_input(Input::Action(Id::NextItem));

    wait_until("the next", || shown.selected_in_results() == Some(second));
    ms(100);
    assert!(shown.typing(), "the person goes on typing");
}

#[gtk::test]
fn the_keyboard_asked_for_the_list_is_not_taken_from_the_person_who_is_typing() {
    let shown = library();
    shown.tester.send_input(Input::Action(Id::Search));
    wait_until("the keyboard in the entry", || shown.typing());

    shown.tester.send_input(Input::Focus);
    shown.tester.process_events();
    ms(200);

    assert!(shown.typing());
}

#[gtk::test]
fn another_area_ends_the_search() {
    let shown = library();
    shown.search_for("slow");
    wait_until("the two rows", || shown.titles().len() == 2);

    shown.tester.send_input(Input::Area(Area::Discover));
    shown.tester.process_events();

    assert!(!shown.showing());
    assert!(!shown.bar().is_search_mode());
}

// --- Closing --------------------------------------------------------------------

#[gtk::test]
fn esc_clears_and_closes_and_gives_the_section_back_as_it_was_without_asking_the_core() {
    let shown = articles(120);
    let adjustment = shown.tester.model().rows.scroll.vadjustment();
    wait_until("the layout", || adjustment.upper() > adjustment.page_size());
    adjustment.set_value(900.0);
    // The rows follow the scroll in the next frame: what is on screen is
    // taken when they have, and not after a time.
    wait_until("the rows at the scroll", || {
        shown
            .titles()
            .first()
            .is_some_and(|title| title != "Article 120")
    });
    let chosen = {
        let model = shown.tester.model();
        let at = 8;
        model.rows.select(at, false);
        model.rows.id_at(at).expect("a row")
    };
    let scrolled = adjustment.value();
    let titles = shown.titles();
    shown.tester.process_events();
    shown.outputs();
    let asked = shown.script.on.list.times();

    shown.search_for("article");
    wait_until("rows", || {
        shown.titles().len() > 3 && shown.page() == "results"
    });
    shown.entry().grab_focus();
    press(gtk::gdk::Key::Escape, gtk::gdk::ModifierType::empty());
    wait_until("the section", || shown.page() == "rows");

    assert!(!shown.bar().is_search_mode(), "closed");
    assert_eq!(shown.entry().text().as_str(), "", "and cleared");
    assert!(!shown.showing());
    assert_eq!(shown.title(), "Inbox");
    // The section is given back as it was, in the frames after the page
    // changes: its scroll too is waited for.
    wait_until("the scroll as it was", || {
        (adjustment.value() - scrolled).abs() < 1.0
    });
    assert!((adjustment.value() - scrolled).abs() < 1.0, "the scroll");
    assert_eq!(shown.tester.model().rows.selected_id(), Some(chosen));
    wait_until("the rows where they were", || shown.titles() == titles);
    assert_eq!(shown.titles(), titles);
    assert_eq!(
        shown.script.on.list.times(),
        asked,
        "the section was not asked again"
    );
    let told = shown.outputs();
    assert!(
        matches!(told.last(), Some(Output::Searching(None))),
        "the window knows the search ended: {told:?}"
    );
}

#[gtk::test]
fn esc_in_the_results_closes_the_search_too() {
    let shown = library();
    shown.search_for("slow");
    wait_until("the two rows", || shown.titles().len() == 2);
    // Enter in the entry takes the keyboard to the results.
    shown.entry().grab_focus();
    press(gtk::gdk::Key::Return, gtk::gdk::ModifierType::empty());
    wait_until("the keyboard in the results", || {
        let view = shown.tester.model().finding.rows.view().clone();
        view.has_focus() || view.focus_child().is_some()
    });

    press(gtk::gdk::Key::Escape, gtk::gdk::ModifierType::empty());
    wait_until("the section", || shown.page() == "rows");
    assert!(!shown.bar().is_search_mode());
    assert_eq!(shown.entry().text().as_str(), "");
}

#[gtk::test]
fn another_section_ends_the_search_and_tells_the_window_that_nothing_is_open() {
    let shown = library();
    shown.search_for("slow");
    wait_until("the two rows", || shown.titles().len() == 2);
    shown.tester.model().finding.rows.choose(0);
    shown.tester.process_events();
    shown.outputs();

    shown.tester.send_input(Input::Show {
        view: View::Archive,
        name: "Archive".to_owned(),
    });
    wait_until("the other section", || {
        shown.page() == "rows" && shown.title() == "Archive" && !shown.bar().is_search_mode()
    });

    assert!(!shown.showing());
    assert_eq!(shown.entry().text().as_str(), "", "what was typed goes");
    assert_eq!(
        shown.entry().placeholder_text().as_deref(),
        Some("Search Archive")
    );
    let told = shown.outputs();
    assert!(
        told.iter()
            .any(|output| matches!(output, Output::Selected(None))),
        "{told:?}"
    );
}

#[gtk::test]
fn an_undo_that_returns_to_a_search_opens_the_bar_with_its_text_and_searches() {
    let shown = library();
    shown.tester.send_input(Input::Search {
        text: "slow".to_owned(),
        item: None,
    });
    wait_until("the results", || shown.showing());

    assert!(shown.bar().is_search_mode());
    assert_eq!(shown.entry().text().as_str(), "slow");
    wait_until("the two rows", || shown.titles().len() == 2);
}

#[gtk::test]
fn an_article_asked_for_from_outside_that_is_not_a_result_ends_the_search() {
    let shown = library();
    shown.search_for("slow");
    wait_until("the two rows", || shown.titles().len() == 2);
    let other = shown.row_of(sample::FAVORITE_ON_THE_WAY).item.id;

    shown.tester.send_input(Input::Select(other));
    wait_until("the section", || {
        shown.page() == "rows" && !shown.bar().is_search_mode()
    });
    wait_until("the article chosen in the section", || {
        shown.tester.model().rows.selected_id() == Some(other)
    });
}

// --- The odd moments (the review) -------------------------------------------------

impl Shown {
    /// Whether the keyboard is in the results.
    fn in_the_results(&self) -> bool {
        let view = self.tester.model().finding.rows.view().clone();
        view.has_focus() || view.focus_child().is_some()
    }

    /// Counts how many times the bar opens or closes in `millis`.
    fn flips(&self, millis: u64) -> usize {
        let count = std::rc::Rc::new(Cell::new(0));
        let seen = std::rc::Rc::clone(&count);
        let id = self
            .bar()
            .connect_search_mode_enabled_notify(move |_| seen.set(seen.get() + 1));
        ms(millis);
        self.bar().disconnect(id);
        count.get()
    }
}

#[gtk::test]
fn two_ctrl_f_in_one_go_close_the_bar_and_it_rests() {
    let shown = library();
    shown.tester.send_input(Input::Action(Id::Search));
    shown.tester.send_input(Input::Action(Id::Search));
    ms(200);

    assert_eq!(shown.flips(300), 0, "the bar is still");
    assert!(!shown.bar().is_search_mode());
}

#[gtk::test]
fn the_undo_of_a_delete_made_in_a_search_comes_back_to_the_search_with_the_article_chosen() {
    let shown = library();
    let work = shown.row_of(sample::IN_THE_WORK_FOLDER).item.id;
    shown.search_for("slow");
    wait_until("the two rows", || shown.titles().len() == 2);
    shown.tester.send_input(Input::Select(work));
    shown.tester.process_events();
    shown.say(Event::Articles(Articles::Removed { items: vec![work] }));
    wait_until("one row", || shown.titles().len() == 1);
    shown.outputs();

    // What the window says (`Window::run`), in one go.
    shown.tester.send_input(Input::Search {
        text: "slow".to_owned(),
        item: Some(work),
    });
    ms(600);

    assert_eq!(shown.flips(300), 0, "the bar is still");
    wait_until("the two rows again", || shown.titles().len() == 2);
    assert_eq!(shown.entry().text().as_str(), "slow");
    assert!(shown.bar().is_search_mode());
    wait_until("the article chosen", || {
        shown.selected_in_results() == Some(work)
    });
    let told = shown.outputs();
    let last = told
        .iter()
        .rev()
        .find(|output| matches!(output, Output::Selected(_)));
    assert!(
        matches!(last, Some(Output::Selected(Some(open))) if open.id == work),
        "the reader has the article: {told:?}"
    );
}

/// The core says `Removed` when the article is deleted, and the Undo is
/// answered before the list has heard it (TAR-080): the search is made again
/// with the article in it, and then the news of the delete comes.
#[gtk::test]
fn the_news_of_a_delete_that_comes_after_its_undo_does_not_take_the_article_out_of_the_results() {
    let shown = library();
    let work = shown.row_of(sample::IN_THE_WORK_FOLDER).item.id;
    shown.tester.send_input(Input::Search {
        text: "slow".to_owned(),
        item: Some(work),
    });
    wait_until("the two rows", || shown.titles().len() == 2);
    wait_until("the article chosen", || {
        shown.selected_in_results() == Some(work)
    });
    shown.outputs();

    shown.say(Event::Articles(Articles::Removed { items: vec![work] }));
    shown.say(Event::Articles(Articles::Changed { items: vec![work] }));
    crate::testing::display::settle();

    assert_eq!(shown.titles().len(), 2);
    assert_eq!(shown.selected_in_results(), Some(work));
    assert!(
        !shown
            .outputs()
            .iter()
            .any(|output| matches!(output, Output::Selected(None))),
        "the reader keeps the article"
    );
}

/// The same news, when the article was deleted again after the Undo: the core
/// does not have it, and it goes.
#[gtk::test]
fn the_news_of_a_delete_of_an_undone_article_that_is_gone_again_takes_it_out_of_the_results() {
    let shown = library();
    let work = shown.row_of(sample::IN_THE_WORK_FOLDER).item.id;
    shown.tester.send_input(Input::Search {
        text: "slow".to_owned(),
        item: Some(work),
    });
    wait_until("the two rows", || shown.titles().len() == 2);
    wait_until("the article chosen", || {
        shown.selected_in_results() == Some(work)
    });

    shown
        .script
        .world
        .lock()
        .expect("a lock")
        .retain(|row| row.item.id != work);
    shown.say(Event::Articles(Articles::Removed { items: vec![work] }));

    wait_until("one row", || shown.titles().len() == 1);
    assert_ne!(shown.selected_in_results(), Some(work));
}

/// The core cannot say whether the article is there: the news said that it
/// was deleted, and it goes.
#[gtk::test]
fn the_news_of_a_delete_of_an_undone_article_goes_on_when_the_core_cannot_answer() {
    let shown = library();
    let work = shown.row_of(sample::IN_THE_WORK_FOLDER).item.id;
    shown.tester.send_input(Input::Search {
        text: "slow".to_owned(),
        item: Some(work),
    });
    wait_until("the two rows", || shown.titles().len() == 2);
    wait_until("the article chosen", || {
        shown.selected_in_results() == Some(work)
    });

    shown.script.on.item.fail(FacadeError::Closed);
    shown.say(Event::Articles(Articles::Removed { items: vec![work] }));

    wait_until("one row", || shown.titles().len() == 1);
}

/// A wish of the section (End, an article asked for from outside) with pages
/// on the way; then a result that is not of the section is chosen and the
/// search is closed: the wish is older than that choice. Says which article
/// stays open and what the window was told when the pages come.
fn a_wish_then_a_result_that_is_not_of_the_section(wish: Input) -> (Option<ItemId>, Vec<Output>) {
    let shown = articles(120);
    let read = shown.row_of("Article 5").item.id;
    shown
        .script
        .world
        .lock()
        .expect("a lock")
        .retain(|row| row.item.id != read);
    let held_at = |shown: &Shown| {
        shown
            .tester
            .model()
            .finding
            .found
            .as_ref()
            .and_then(|found| found.held.iter().position(|row| row.item.id == read))
    };
    let pages = shown.script.on.list.hold();
    shown.tester.send_input(wish);
    wait_until("a page", || pages.waiting() == 1);
    shown.search_for("Article 5");
    wait_until("the result", || held_at(&shown).is_some());
    let at = held_at(&shown).expect("a place");
    shown.tester.model().finding.rows.choose(at);
    crate::testing::display::settle();
    shown.tester.send_input(Input::Finding(Message::Close));
    wait_until("the section", || !shown.showing());
    crate::testing::display::settle();
    assert_eq!(shown.tester.model().open_apart(), Some(read));
    shown.outputs();

    let held = shown.tester.model().listing.held().len();
    let last = shown
        .tester
        .model()
        .listing
        .held()
        .next_page()
        .expect("a page");
    let all: Vec<_> = shown
        .script
        .world
        .lock()
        .expect("a lock")
        .iter()
        .filter(|row| row.item.id.0 < last.id.0)
        .cloned()
        .collect();
    let rows: Vec<_> = all.iter().take(50).cloned().collect();
    pages.open();
    assert!(pages.answer(lectern_core::facade::row::Page {
        next: rows
            .last()
            .filter(|_| all.len() > 50)
            .map(|row| lectern_core::library::items::Cursor::from(&row.item)),
        rows,
    }));
    wait_until("the page", || {
        shown.tester.model().listing.held().len() > held
    });
    crate::testing::display::settle();
    let open = shown.tester.model().open_apart();
    let outputs = shown.outputs();
    (open, outputs)
}

#[gtk::test]
fn an_end_pressed_before_a_search_does_not_change_the_article_kept_open_after_it() {
    let (open, outputs) = a_wish_then_a_result_that_is_not_of_the_section(Input::End);
    assert_eq!(open, Some(ItemId(5)), "{outputs:?}");
    assert!(outputs.is_empty(), "{outputs:?}");
}

#[gtk::test]
fn an_article_asked_for_before_a_search_does_not_change_the_article_kept_open_after_it() {
    let (open, outputs) =
        a_wish_then_a_result_that_is_not_of_the_section(Input::Select(ItemId(60)));
    assert_eq!(open, Some(ItemId(5)), "{outputs:?}");
    assert!(outputs.is_empty(), "{outputs:?}");
}

#[gtk::test]
fn the_open_result_that_is_deleted_gives_the_choice_to_the_next_one_and_the_keyboard_stays() {
    let shown = articles(60);
    shown.search_for("article");
    wait_until("the rows", || shown.titles().len() > 5);
    shown.entry().grab_focus();
    press(gtk::gdk::Key::Return, gtk::gdk::ModifierType::empty());
    wait_until("the keyboard in the results", || shown.in_the_results());
    for _ in 0..4 {
        shown.tester.send_input(Input::Action(Id::NextItem));
        shown.tester.process_events();
    }
    let (open, next) = {
        let model = shown.tester.model();
        let at = model.finding.rows.selected().expect("a choice");
        (
            model.finding.rows.id_at(at).expect("a row"),
            model.finding.rows.id_at(at + 1).expect("a row"),
        )
    };
    shown.outputs();

    shown.say(Event::Articles(Articles::Removed { items: vec![open] }));
    ms(200);

    let told = shown.outputs();
    eprintln!(
        "deleted {open:?}, next {next:?}, told {told:?}, selected {:?}",
        shown.selected_in_results()
    );
    assert_eq!(shown.selected_in_results(), Some(next));
    assert!(
        matches!(told.as_slice(), [Output::Selected(Some(open))] if open.id == next),
        "{told:?}"
    );
    assert!(shown.in_the_results());
}

#[gtk::test]
fn the_only_result_deleted_leaves_nothing_open() {
    let shown = library();
    let work = shown.row_of(sample::IN_THE_WORK_FOLDER).item.id;
    shown.search_for("train");
    wait_until("the row", || shown.titles().len() == 1);
    shown.tester.send_input(Input::Select(work));
    shown.tester.process_events();
    shown.outputs();

    shown.say(Event::Articles(Articles::Removed { items: vec![work] }));
    ms(200);

    let told = shown.outputs();
    assert!(
        matches!(told.as_slice(), [Output::Selected(None)]),
        "{told:?}"
    );
}

#[gtk::test]
fn enter_before_the_results_come_takes_the_keyboard_to_them_when_they_do() {
    let shown = library();
    shown.tester.send_input(Input::Action(Id::Search));
    wait_until("the keyboard in the entry", || shown.typing());
    shown.type_in("slow");
    press(gtk::gdk::Key::Return, gtk::gdk::ModifierType::empty());
    wait_until("the two rows", || shown.titles().len() == 2);
    ms(200);
    assert!(shown.in_the_results());
}

#[gtk::test]
fn enter_before_the_results_of_a_new_text_does_not_go_to_the_old_ones() {
    let shown = library();
    shown.search_for("slow");
    wait_until("the two rows", || shown.titles().len() == 2);
    shown.entry().grab_focus();
    shown.type_in("train");
    press(gtk::gdk::Key::Return, gtk::gdk::ModifierType::empty());
    wait_until("the row of the new text", || shown.titles().len() == 1);
    ms(200);
    assert!(shown.in_the_results());
}

#[gtk::test]
fn a_search_that_fails_does_not_leave_the_results_of_another_text() {
    let shown = library();
    shown.search_for("slow");
    wait_until("the two rows", || shown.titles().len() == 2);
    shown.script.on.search.fail(FacadeError::Closed);
    shown.type_in("train");
    shown.notices.wait_for(1);
    ms(100);

    assert_eq!(shown.entry().text().as_str(), "train");
    assert_eq!(
        shown.page(),
        "rows",
        "the section, and not what \"slow\" found"
    );
}

#[gtk::test]
fn typing_erasing_and_coming_back_fast_shows_only_the_last_text() {
    let shown = library();
    let search = shown.script.on.search.hold();
    shown.tester.send_input(Input::Action(Id::Search));
    shown.type_in("slow");
    wait_until("the first", || search.arrived() == 1);
    // Erased before the answer, and the answer comes before the pause ends.
    shown.type_in("");
    search.answer(Some(found_for(&shown, Scope::Library, "slow")));
    ms(150);
    assert_eq!(shown.page(), "rows", "nothing flashes inside the pause");
    ms(400);
    assert_eq!(shown.page(), "rows");
    assert!(!shown.showing());

    // Closed while the question is out, opened again with nothing typed.
    shown.type_in("slow");
    wait_until("the second", || search.arrived() == 2);
    shown.tester.send_input(Input::Action(Id::Search));
    shown.tester.process_events();
    shown.tester.send_input(Input::Action(Id::Search));
    shown.tester.process_events();
    search.answer(Some(found_for(&shown, Scope::Library, "slow")));
    ms(400);
    assert!(shown.bar().is_search_mode());
    assert_eq!(shown.entry().text().as_str(), "");
    assert!(!shown.showing());
}

fn found_for(shown: &Shown, scope: Scope, typed: &str) -> lectern_core::facade::answer::Search {
    let fixture = Fixture::with_library();
    let _ = shown;
    found(&fixture, scope, typed)
}

impl Shown {
    /// With the first article of the section chosen, opens the result from the
    /// folder Work and ends the search.
    fn read_a_result_and_close(&self) -> (ItemId, ItemId) {
        let plain = self.row_of(sample::PLAIN).item.id;
        let work = self.row_of(sample::IN_THE_WORK_FOLDER).item.id;
        self.tester.send_input(Input::Select(plain));
        self.tester.process_events();
        self.search_for("train");
        wait_until("the row", || self.titles().len() == 1);
        self.tester.send_input(Input::Select(work));
        self.tester.process_events();
        self.tester.send_input(Input::Action(Id::Search));
        wait_until("the section", || self.page() == "rows");
        ms(50);
        self.outputs();
        (plain, work)
    }
}

#[gtk::test]
fn erasing_the_text_leaves_the_open_result_in_the_reader_and_the_next_search_marks_it() {
    let shown = library();
    let work = shown.row_of(sample::IN_THE_WORK_FOLDER).item.id;
    shown.search_for("train");
    wait_until("the row", || shown.titles().len() == 1);
    shown.tester.send_input(Input::Select(work));
    shown.tester.process_events();
    shown.outputs();

    shown.type_in("");
    wait_until("the section", || shown.page() == "rows");
    shown.type_in("slow");
    wait_until("the results", || {
        shown.showing() && shown.titles().len() == 2
    });

    assert_eq!(shown.selected_in_results(), Some(work));
    let told = shown.outputs();
    assert!(
        told.iter()
            .all(|output| !matches!(output, Output::Selected(_))),
        "{told:?}"
    );
}

#[gtk::test]
fn a_result_that_is_a_row_of_the_section_is_the_one_chosen_there_when_the_search_ends() {
    let shown = library();
    let plain = shown.row_of(sample::PLAIN).item.id;
    let other = shown.row_of(sample::DOCUMENT).item.id;
    shown.tester.send_input(Input::Select(other));
    shown.tester.process_events();
    shown.search_for("slow");
    wait_until("the two rows", || shown.titles().len() == 2);
    shown.tester.send_input(Input::Select(plain));
    shown.tester.process_events();
    shown.outputs();

    shown.tester.send_input(Input::Action(Id::Search));
    wait_until("the section", || shown.page() == "rows");
    ms(50);

    assert_eq!(shown.tester.model().rows.selected_id(), Some(plain));
    let told = shown.outputs();
    assert!(
        told.iter()
            .all(|output| !matches!(output, Output::Selected(_))),
        "{told:?}"
    );
}

#[gtk::test]
fn the_reader_follows_the_result_that_stayed_open_after_the_search() {
    let shown = library();
    let (plain, work) = shown.read_a_result_and_close();

    // A favorite now: its buttons know.
    shown.change_world(|world| {
        for row in world.iter_mut().filter(|row| row.item.id == work) {
            row.item.liked = true;
        }
    });
    shown.say(Event::Articles(Articles::Changed { items: vec![work] }));
    ms(100);
    let told = shown.outputs();
    assert!(
        matches!(told.as_slice(), [Output::Updated(open)] if open.id == work && open.liked),
        "{told:?}"
    );

    // Deleted: the section's choice comes back.
    shown.say(Event::Articles(Articles::Removed { items: vec![work] }));
    ms(100);
    let told = shown.outputs();
    assert!(
        matches!(told.as_slice(), [Output::Selected(Some(open))] if open.id == plain),
        "{told:?}"
    );
}

#[gtk::test]
fn the_result_that_stayed_open_is_marked_when_it_comes_to_the_section() {
    let shown = library();
    let (_, work) = shown.read_a_result_and_close();

    shown.change_world(|world| {
        for row in world.iter_mut().filter(|row| row.item.id == work) {
            row.item.folder_id = None;
            row.folder = None;
        }
    });
    shown.say(Event::Articles(Articles::Changed { items: vec![work] }));
    wait_until("its row to be marked", || {
        shown.tester.model().rows.selected_id() == Some(work)
    });

    let told = shown.outputs();
    assert!(
        told.iter()
            .all(|output| !matches!(output, Output::Selected(_))),
        "the reader keeps its place: {told:?}"
    );
}

#[gtk::test]
fn another_section_closes_the_result_that_stayed_open() {
    let shown = library();
    shown.read_a_result_and_close();
    shown.tester.send_input(Input::Show {
        view: View::Archive,
        name: "Archive".to_owned(),
    });
    ms(100);
    let told = shown.outputs();
    assert!(
        matches!(told.first(), Some(Output::Selected(None))),
        "{told:?}"
    );
}

#[gtk::test]
fn what_is_typed_right_after_ctrl_f_is_not_selected_again() {
    let shown = library();
    shown.search_for("slow");
    let entry = shown.entry();

    super::select_the_text(&entry);
    assert_eq!(entry.selection_bounds(), Some((0, 4)));
    // The first letter replaces the text, before the entry is at rest.
    entry.set_text("r");
    entry.set_position(1);
    ms(100);

    assert_eq!(entry.selection_bounds(), None, "the next one goes after it");
}

// --- Twenty thousand articles ---------------------------------------------------

/// Watches the GTK thread: the longest time the loop went without running a
/// timer that asks to run every 2 ms is the longest time something held it.
struct Stalls {
    worst: std::rc::Rc<Cell<Duration>>,
    source: Option<gtk::glib::SourceId>,
}

impl Stalls {
    fn watch() -> Self {
        let last = std::rc::Rc::new(Cell::new(Instant::now()));
        let worst = std::rc::Rc::new(Cell::new(Duration::ZERO));
        let source = gtk::glib::timeout_add_local(Duration::from_millis(2), {
            let (last, worst) = (last.clone(), worst.clone());
            move || {
                worst.set(worst.get().max(last.get().elapsed()));
                last.set(Instant::now());
                gtk::glib::ControlFlow::Continue
            }
        });
        Self {
            worst,
            source: Some(source),
        }
    }

    fn worst(&self) -> Duration {
        self.worst.replace(Duration::ZERO)
    }
}

impl Drop for Stalls {
    fn drop(&mut self) {
        if let Some(source) = self.source.take() {
            source.remove();
        }
    }
}

/// Whether other work is using the machine: the load of the last minute is over
/// half a core for each core.
fn machine_is_busy() -> bool {
    let load = std::fs::read_to_string("/proc/loadavg")
        .ok()
        .and_then(|text| text.split_whitespace().next()?.parse::<f64>().ok());
    let cores = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    load.is_some_and(|load| load > f64::from(u32::try_from(cores).unwrap_or(u32::MAX)) / 2.0)
}

#[gtk::test]
fn a_search_of_twenty_thousand_shows_its_first_page_in_half_a_second_and_never_holds_the_screen() {
    let shown = articles(20_000);
    shown.tester.send_input(Input::Action(Id::Search));
    shown.tester.process_events();
    let stalls = Stalls::watch();

    // From what the bar says (after its pause) to the rows on screen.
    shown.type_in("article");
    wait_until("the question", || shown.script.on.search.times() == 1);
    let asked = Instant::now();
    wait_until("the first rows", || {
        shown.showing()
            && shown
                .titles()
                .first()
                .is_some_and(|title| title == "Article 20000")
    });
    let first_page = asked.elapsed();
    assert_eq!(shown.held(), PAGE);
    assert_eq!(shown.subtitle(), "20000 articles");
    let stall = stalls.worst();

    // Then the end: every page of the 20,000.
    let started = Instant::now();
    shown.tester.send_input(Input::Finding(Message::End));
    wait_until("the last result", || {
        shown.selected_in_results() == Some(ItemId(1)) && shown.held() == 20_000
    });
    let to_the_end = started.elapsed();
    let end_stall = stalls.worst();

    // Closing gives the section back, with no wait.
    let started = Instant::now();
    shown.entry().grab_focus();
    shown.tester.send_input(Input::Action(Id::Search));
    wait_until("the section", || shown.page() == "rows");
    let closed = started.elapsed();
    let close_stall = stalls.worst();

    eprintln!(
        "TAR-068 measures: first page {first_page:?} after the question (longest stall \
         {stall:?}); End, 20,000 results, {to_the_end:?} (longest stall {end_stall:?}); \
         closing {closed:?} (longest stall {close_stall:?})"
    );
    if machine_is_busy() {
        eprintln!("TAR-068: the machine is busy, the numbers are not asserted");
        return;
    }
    assert!(first_page < Duration::from_millis(500), "{first_page:?}");
    for (what, stall) in [
        ("the first page", stall),
        ("going to the end", end_stall),
        ("closing", close_stall),
    ] {
        assert!(
            stall < Duration::from_millis(100),
            "{what} held the screen for {stall:?}"
        );
    }
}

// --- The pictures ---------------------------------------------------------------

/// The search in the three sizes of the design, light and dark, for each state:
/// written to `_build/pictures/`, to be put beside the approved ones
/// (`design/screenshots/shell/shell-search-dark.png`).
#[gtk::test]
fn the_search_in_pictures() {
    use crate::testing::picture::{self, Shot, SHOTS};
    let width = |shot: Shot| match shot.name {
        "wide" => 386,
        "medium" => 358,
        _ => shot.width,
    };
    let photograph_all = |shown: &Shown, name: &str| {
        for shot in SHOTS {
            let narrow = shot.name == "narrow";
            shown.tester.send_input(Input::Layout(if narrow {
                crate::contract::Layout::Pages
            } else {
                crate::contract::Layout::Split
            }));
            for look in [Look::Light, Look::Dark] {
                let sized = Shot {
                    width: width(shot),
                    ..shot
                };
                picture::photograph(&shown.window, sized, look, &format!("search-{name}"));
            }
        }
    };
    let states: [(&str, View, &str); 4] = [
        ("results", INBOX, "a"),
        ("results-in-favorites", View::Liked, "a"),
        ("none", INBOX, "zzzxyzzy"),
        ("none-in-a-section", View::Archive, "zzzxyzzy"),
    ];
    for (name, view, typed) in states {
        let fixture = Fixture::with_library();
        let work = fixture.row(sample::IN_THE_WORK_FOLDER).item.id;
        for name in ["alpha", "beta"] {
            let name = lectern_core::facade::input::Name::new(name).expect("a name");
            fixture
                .run(fixture.core().add_tag(work, name))
                .expect("a tag");
        }
        let shown = open(fixture, view);
        shown.search_for(typed);
        ms(300);
        photograph_all(&shown, name);
    }
    // The bar open, and nothing typed yet.
    let shown = library();
    shown.tester.send_input(Input::Action(Id::Search));
    ms(300);
    photograph_all(&shown, "open");
}

#[gtk::test]
fn the_entry_has_a_name_for_a_screen_reader_and_it_says_where_the_search_looks() {
    let shown = library();
    shown.tester.send_input(Input::Action(Id::Search));
    shown.tester.process_events();
    assert!(
        gtk::test_accessible_has_property(&shown.entry(), gtk::AccessibleProperty::Label),
        "an entry with only a placeholder is read as a field with no name"
    );
}
