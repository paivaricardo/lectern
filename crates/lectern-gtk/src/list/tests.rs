// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What a person sees and does in the list, one rule per test. Each test names
//! the rule it proves, and was seen to fail when the rule was broken (see
//! `plans/TAR-067.md`). The rules of what the list holds, which rows stay and
//! which go when the core speaks, are tested in `core::listing`, with no
//! display; here are the rules of what is drawn, what is selected and what is
//! asked.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use lectern_core::content::images::CachedImage;
use lectern_core::facade::events::{Articles, Came};
use lectern_core::facade::state::{Account, Status, Token};
use lectern_core::facade::{Event, FacadeError};
use relm4::gtk::prelude::*;
use relm4::{adw, gtk};

use super::*;
use crate::contract::{Area, FolderId, ItemId, Layout, Notice, TagId, INBOX};
use crate::testing::display::{press, start_application, wait_until, Look};
use crate::testing::fixture::{sample, Fixture, Notices};
use crate::testing::scripted::Script;
use crate::testing::widget_inspection::find_all_descendants_by_css_class;
use crate::testing::ComponentTester;
use lectern_core::facade::row::Page;

thread_local! {
    /// What the clock of the rows says, in seconds, when a test sets it.
    static NOW: Cell<i64> = const { Cell::new(0) };
}

/// The list, in a window, on a scripted door.
struct Shown {
    // The tester goes first: the window is destroyed after the list is.
    tester: ComponentTester<List>,
    window: gtk::Window,
    notices: Notices,
    script: Arc<Script>,
    /// When the list was launched.
    born: std::time::Instant,
}

impl Drop for Shown {
    fn drop(&mut self) {
        self.window.destroy();
    }
}

/// The list of `view`, mapped, in a window of 386 x 700 (the width of the
/// pane at 1400 sp).
fn open(fixture: Fixture, view: View) -> Shown {
    start_application();
    Look::Light.apply();
    open_started(fixture, view)
}

/// [`open`], with the application started and its look applied already.
fn open_started(fixture: Fixture, view: View) -> Shown {
    let (core, script) = fixture.scripted();
    let (toasts, notices) = Notices::collect();
    let born = std::time::Instant::now();
    let tester = ComponentTester::<List>::launch_keeping(
        Init {
            view,
            area: Area::ToRead,
            services: Services { core, toasts },
        },
        fixture,
    );
    tester
        .model()
        .rows
        .context()
        .clock
        .set(|| NOW.with(Cell::get));
    let window = gtk::Window::builder()
        .default_width(386)
        .default_height(700)
        .child(tester.widget())
        .build();
    window.present();
    wait_until("the list to be on screen", || window.is_mapped());
    Shown {
        tester,
        window,
        notices,
        script,
        born,
    }
}

impl Shown {
    /// The rows that have widgets, from the top.
    fn on_screen(&self) -> Vec<gtk::Widget> {
        // The view keeps a few widgets that are not shown, ready to be used
        // again: they still have the text of the last article they showed.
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

    /// The titles that are on screen, from the top.
    fn titles(&self) -> Vec<String> {
        self.on_screen()
            .iter()
            .filter_map(|row| text(row, "list-title"))
            .collect()
    }

    fn wait_for_titles(&self, titles: &[&str]) {
        wait_until(&format!("the rows {titles:?}"), || self.titles() == titles);
    }

    fn row(&self, title: &str) -> gtk::Widget {
        self.on_screen()
            .into_iter()
            .find(|row| text(row, "list-title").as_deref() == Some(title))
            .unwrap_or_else(|| panic!("no row on screen titled {title:?}: {:?}", self.titles()))
    }

    fn held(&self) -> usize {
        self.tester.model().listing.held().len()
    }

    fn selected(&self) -> Option<ItemId> {
        self.tester.model().rows.selected_id()
    }

    fn outputs(&self) -> Vec<Output> {
        self.tester.process_events();
        std::iter::from_fn(|| self.tester.try_recv_output()).collect()
    }

    fn pane_page(&self) -> String {
        self.tester
            .model()
            .pages
            .visible_child_name()
            .map_or_default(|name| name.to_string())
    }
}

/// The text of the first label of `class` in `row` that is shown.
fn text(row: &gtk::Widget, class: &str) -> Option<String> {
    find_all_descendants_by_css_class(row, class)
        .into_iter()
        .find_map(|widget| {
            let label = widget.downcast::<gtk::Label>().ok()?;
            (label.is_visible() && label.is_child_visible()).then(|| label.text().to_string())
        })
}

fn visible(row: &gtk::Widget, class: &str) -> bool {
    find_all_descendants_by_css_class(row, class)
        .iter()
        .any(gtk::prelude::WidgetExt::is_visible)
}

// --- What a row shows ---------------------------------------------------------

#[gtk::test]
fn a_started_article_has_its_ring_the_time_left_its_two_tags_its_star_and_its_date() {
    let shown = open(Fixture::with_library(), INBOX);
    shown.wait_for_titles(&[
        sample::DOCUMENT,
        sample::NO_TEXT_TO_SHOW,
        sample::FAVORITE_ON_THE_WAY,
        sample::PLAIN,
    ]);

    let row = shown.row(sample::FAVORITE_ON_THE_WAY);

    // 820 words, 45% seen: the 55% left is 451 words, two minutes.
    assert_eq!(text(&row, "list-reading").as_deref(), Some("2 min left"));
    assert!(visible(&row, "list-ring"), "a ring for what was started");
    assert_eq!(
        text(&row, "list-author").as_deref(),
        Some("Bruno <bruno@example.org>"),
        "the author is text, never markup"
    );
    assert_eq!(
        text(&row, "list-source").as_deref(),
        Some("markup.example.org")
    );
    let chips = find_all_descendants_by_css_class(&row, "list-chip");
    let names: Vec<String> = chips
        .iter()
        .filter(|chip| chip.is_visible())
        .filter_map(|chip| chip.clone().downcast::<gtk::Label>().ok())
        .map(|label| label.text().to_string())
        .collect();
    assert_eq!(names, ["essays", "web"]);
    assert!(
        chips.iter().all(|chip| chip.has_css_class("tag-chip")),
        "the one look of a tag in the whole app"
    );
    assert!(!visible(&row, "list-more"), "two tags need no +N");
    assert!(star_is_shown(&row), "the star of a favorite");
}

fn star_is_shown(row: &gtk::Widget) -> bool {
    find_all_descendants_by_css_class(row, "list-mark")
        .into_iter()
        .filter_map(|widget| widget.downcast::<gtk::Image>().ok())
        .any(|image| image.is_visible() && image.icon_name().as_deref() == Some("starred-symbolic"))
}

fn marks(row: &gtk::Widget) -> Vec<String> {
    find_all_descendants_by_css_class(row, "list-mark")
        .into_iter()
        .filter_map(|widget| widget.downcast::<gtk::Image>().ok())
        .filter(gtk::prelude::WidgetExt::is_visible)
        .filter_map(|image| image.icon_name().map(|name| name.to_string()))
        .collect()
}

impl Shown {
    /// What the core answers from now on: the test changes the world and says
    /// which articles changed, as the core would.
    fn change_world(&self, edit: impl FnOnce(&mut Vec<Row>)) {
        edit(&mut self.script.world.lock().expect("a lock"));
    }

    fn say(&self, event: Event) {
        self.tester.send_input(Input::Core(event));
    }

    fn changed(&self, items: &[i64]) {
        self.say(Event::Articles(Articles::Changed {
            items: items.iter().map(|id| ItemId(*id)).collect(),
        }));
    }

    fn removed(&self, items: &[i64]) {
        self.say(Event::Articles(Articles::Removed {
            items: items.iter().map(|id| ItemId(*id)).collect(),
        }));
    }

    fn connect_account(&self) {
        self.say(Event::Status(Status {
            account: Account::Connected {
                username: None,
                sync: true,
                last_sync: None,
                token: Token::Working,
            },
            ..Status::nothing()
        }));
        self.tester.process_events();
    }

    fn wait_for_rows(&self, count: usize) {
        wait_until(&format!("{count} rows held"), || self.held() == count);
    }
}

#[gtk::test]
fn a_finished_article_says_so_in_the_success_color_and_a_row_not_downloaded_says_that() {
    let shown = open(Fixture::with_library(), View::Archive);
    shown.wait_for_titles(&[
        sample::ARCHIVED_FAVORITE_ONLY_HERE,
        sample::NOT_DOWNLOADED,
        sample::FINISHED_LONG_TITLE,
    ]);

    let finished = shown.row(sample::FINISHED_LONG_TITLE);
    assert_eq!(text(&finished, "list-reading").as_deref(), Some("Finished"));
    assert!(visible(&finished, "success"));
    assert!(!visible(&finished, "list-ring"));

    let not_downloaded = shown.row(sample::NOT_DOWNLOADED);
    assert_eq!(
        text(&not_downloaded, "list-reading").as_deref(),
        Some("Not downloaded")
    );
}

#[gtk::test]
fn an_article_not_started_says_how_long_it_takes_and_nothing_when_it_has_no_text() {
    let shown = open(Fixture::with_library(), INBOX);
    shown.wait_for_titles(&[
        sample::DOCUMENT,
        sample::NO_TEXT_TO_SHOW,
        sample::FAVORITE_ON_THE_WAY,
        sample::PLAIN,
    ]);

    // 1,450 words at 238 a minute.
    assert_eq!(
        text(&shown.row(sample::PLAIN), "list-reading").as_deref(),
        Some("6 min")
    );
    assert_eq!(
        text(&shown.row(sample::NO_TEXT_TO_SHOW), "list-reading"),
        None
    );
}

#[gtk::test]
fn more_than_two_tags_are_two_and_a_count_of_the_rest() {
    let shown = open(Fixture::with_library(), INBOX);
    shown.wait_for_titles(&[
        sample::DOCUMENT,
        sample::NO_TEXT_TO_SHOW,
        sample::FAVORITE_ON_THE_WAY,
        sample::PLAIN,
    ]);
    let (garden, unused) = {
        let rows = shown.tester.model().listing.held().rows().to_vec();
        let tags: Vec<_> = rows.iter().flat_map(|row| row.tags.clone()).collect();
        (tags[0].clone(), tags[1].clone())
    };
    shown.change_world(|world| {
        let row = world
            .iter_mut()
            .find(|row| row.item.title.as_deref() == Some(sample::FAVORITE_ON_THE_WAY))
            .expect("a row");
        row.tags.push(garden);
        row.tags.push(unused);
    });
    shown.changed(&[2]);

    wait_until("the count of the rest", || {
        text(&shown.row(sample::FAVORITE_ON_THE_WAY), "list-more").as_deref() == Some("+2")
    });
}

#[gtk::test]
fn an_archived_article_in_another_list_says_so_and_in_the_archive_it_does_not() {
    let fixture = Fixture::with_library();
    let shown = open(fixture, View::Liked);
    shown.wait_for_titles(&[
        sample::ARCHIVED_FAVORITE_ONLY_HERE,
        sample::FAVORITE_ON_THE_WAY,
    ]);

    let archived = shown.row(sample::ARCHIVED_FAVORITE_ONLY_HERE);
    assert_eq!(
        marks(&archived),
        ["box-symbolic", "starred-symbolic"],
        "archived, then the star"
    );
    assert_eq!(
        marks(&shown.row(sample::FAVORITE_ON_THE_WAY)),
        ["starred-symbolic"]
    );
    drop(shown);

    let in_the_archive = open(Fixture::with_library(), View::Archive);
    in_the_archive.wait_for_titles(&[
        sample::ARCHIVED_FAVORITE_ONLY_HERE,
        sample::NOT_DOWNLOADED,
        sample::FINISHED_LONG_TITLE,
    ]);
    assert_eq!(
        marks(&in_the_archive.row(sample::ARCHIVED_FAVORITE_ONLY_HERE)),
        ["starred-symbolic"],
        "every row of the Archive is archived: no mark"
    );
}

#[gtk::test]
fn the_crossed_cloud_is_on_an_article_only_in_lectern_and_only_with_an_account() {
    let shown = open(Fixture::with_library(), View::Liked);
    shown.wait_for_titles(&[
        sample::ARCHIVED_FAVORITE_ONLY_HERE,
        sample::FAVORITE_ON_THE_WAY,
    ]);
    let only_here = || shown.row(sample::ARCHIVED_FAVORITE_ONLY_HERE);
    assert!(!marks(&only_here()).contains(&"cloud-disabled-symbolic".to_owned()));

    shown.connect_account();

    assert!(marks(&only_here()).contains(&"cloud-disabled-symbolic".to_owned()));
    assert!(
        !marks(&shown.row(sample::FAVORITE_ON_THE_WAY))
            .contains(&"cloud-disabled-symbolic".to_owned()),
        "an article on Instapaper has none"
    );
}

#[gtk::test]
fn the_dates_are_read_again_at_the_next_minute_by_the_one_timer_of_the_pane() {
    let shown = open_articles(3);
    wait_until("the timer", || shown.tester.model().wake.due_in().is_some());
    let due = shown.tester.model().wake.due_in().expect("a timer");
    assert!(
        due <= std::time::Duration::from_secs(60),
        "the next minute, not the next day: {due:?}"
    );

    let row = shown.row("Article 3");
    wait_until("today", || {
        text(&row, "list-date").as_deref() == Some("Today")
    });
    NOW.with(|now| now.set(now.get() + 86_400));
    shown.tester.send_input(Input::Woke(0));
    wait_until("yesterday", || {
        text(&row, "list-date").as_deref() == Some("Yesterday")
    });
}

#[gtk::test]
fn the_date_is_the_day_of_the_calendar_and_turns_at_midnight_with_no_row_rebuilt() {
    let shown = open(Fixture::with_library(), INBOX);
    NOW.with(|now| now.set(60));
    shown.tester.send_input(Input::NewDay);
    shown.wait_for_titles(&[
        sample::DOCUMENT,
        sample::NO_TEXT_TO_SHOW,
        sample::FAVORITE_ON_THE_WAY,
        sample::PLAIN,
    ]);
    let row = shown.row(sample::PLAIN);
    wait_until("today", || {
        text(&row, "list-date").as_deref() == Some("Today")
    });

    // A day later, the same row, drawn again where it is.
    NOW.with(|now| now.set(60 + 86_400));
    shown.tester.send_input(Input::NewDay);

    wait_until("yesterday", || {
        text(&row, "list-date").as_deref() == Some("Yesterday")
    });
    assert_eq!(shown.row(sample::PLAIN), row, "the widget is the same one");
}

// --- Choosing a row -----------------------------------------------------------

/// `n` plain articles, open and on screen.
fn open_articles(count: i64) -> Shown {
    let shown = open(Fixture::with_articles(count), INBOX);
    wait_until("the first rows", || shown.held() > 0);
    // And laid out: the size of the scroll is known only after a frame.
    wait_until("the layout", || {
        shown.tester.model().rows.scroll.vadjustment().upper() > 0.0
    });
    shown
}

fn selected_title(shown: &Shown) -> Option<String> {
    let id = shown.selected()?;
    shown
        .tester
        .model()
        .listing
        .held()
        .rows()
        .iter()
        .find(|row| row.item.id == id)
        .and_then(|row| row.item.title.clone())
}

#[gtk::test]
fn choosing_a_row_tells_the_window_which_article_and_what_its_buttons_need() {
    let shown = open(Fixture::with_library(), INBOX);
    shown.wait_for_titles(&[
        sample::DOCUMENT,
        sample::NO_TEXT_TO_SHOW,
        sample::FAVORITE_ON_THE_WAY,
        sample::PLAIN,
    ]);
    shown.outputs();

    // What a click on the third row does to the model.
    shown.tester.model().rows.select(2, false);

    let outputs = shown.outputs();
    assert!(
        matches!(
            outputs.as_slice(),
            [Output::Selected(Some(OpenItem {
                id: ItemId(2),
                archived: false,
                liked: true
            }))]
        ),
        "{outputs:?}"
    );
}

#[gtk::test]
fn activating_a_row_tells_the_window_which_article_the_person_means_to_read() {
    let shown = open_articles(5);
    shown.tester.model().rows.select(1, false);
    shown.outputs();

    shown
        .tester
        .model()
        .rows
        .view()
        .emit_by_name::<()>("activate", &[&1_u32]);

    let outputs = shown.outputs();
    assert!(
        matches!(outputs.as_slice(), [Output::Activated(ItemId(4))]),
        "{outputs:?}"
    );
}

#[gtk::test]
fn j_and_k_move_by_one_row_and_with_none_chosen_they_begin_at_the_first() {
    let shown = open_articles(5);
    shown.outputs();

    shown.tester.send_input(Input::Action(Id::PreviousItem));
    shown.tester.process_events();
    assert_eq!(selected_title(&shown).as_deref(), Some("Article 5"));

    shown.tester.send_input(Input::Action(Id::NextItem));
    shown.tester.send_input(Input::Action(Id::NextItem));
    shown.tester.process_events();
    assert_eq!(selected_title(&shown).as_deref(), Some("Article 3"));

    shown.tester.send_input(Input::Action(Id::PreviousItem));
    shown.tester.process_events();
    assert_eq!(selected_title(&shown).as_deref(), Some("Article 4"));
    // The two moves that came together are told as one: where they ended.
    assert_eq!(shown.outputs().len(), 3);
}

#[gtk::test]
fn j_on_the_last_row_held_waits_for_the_next_page_and_moves_to_its_first_row() {
    let shown = open_articles(120);
    shown.tester.model().rows.select(49, false);
    shown.tester.process_events();
    assert_eq!(selected_title(&shown).as_deref(), Some("Article 71"));

    shown.tester.send_input(Input::Action(Id::NextItem));

    wait_until("the next row", || {
        selected_title(&shown).as_deref() == Some("Article 70")
    });
}

#[gtk::test]
fn the_arrow_keys_home_and_end_move_in_the_list_and_end_goes_to_the_last_article_not_the_last_loaded(
) {
    let shown = open_articles(120);
    let view = shown.tester.model().rows.view().clone();
    view.grab_focus();
    shown.tester.process_events();

    press(gtk::gdk::Key::Down, gtk::gdk::ModifierType::empty());
    press(gtk::gdk::Key::Down, gtk::gdk::ModifierType::empty());
    assert_eq!(selected_title(&shown).as_deref(), Some("Article 119"));
    press(gtk::gdk::Key::Up, gtk::gdk::ModifierType::empty());
    assert_eq!(selected_title(&shown).as_deref(), Some("Article 120"));
    press(gtk::gdk::Key::Down, gtk::gdk::ModifierType::empty());

    press(gtk::gdk::Key::End, gtk::gdk::ModifierType::empty());
    wait_until("the last article", || {
        selected_title(&shown).as_deref() == Some("Article 1")
    });
    assert_eq!(shown.held(), 120, "every page came");

    press(gtk::gdk::Key::Home, gtk::gdk::ModifierType::empty());
    assert_eq!(selected_title(&shown).as_deref(), Some("Article 120"));
}

#[gtk::test]
fn enter_on_the_chosen_row_activates_it() {
    let shown = open_articles(5);
    let view = shown.tester.model().rows.view().clone();
    shown.tester.model().rows.select(0, false);
    view.grab_focus();
    shown.outputs();

    press(gtk::gdk::Key::Return, gtk::gdk::ModifierType::empty());

    let outputs = shown.outputs();
    assert!(
        outputs
            .iter()
            .any(|output| matches!(output, Output::Activated(ItemId(5)))),
        "{outputs:?}"
    );
}

#[gtk::test]
fn an_article_from_outside_that_is_held_is_chosen_and_brought_into_view() {
    let shown = open_articles(30);
    shown.outputs();
    // Article 3 is far below the first screen.
    shown.tester.send_input(Input::Select(ItemId(3)));

    wait_until("the article", || shown.selected() == Some(ItemId(3)));
    wait_until("the view to move", || {
        shown.tester.model().rows.scroll.vadjustment().value() > 0.0
    });
}

#[gtk::test]
fn an_article_from_outside_that_is_on_a_page_not_loaded_is_asked_for_page_by_page_until_it_comes() {
    let shown = open_articles(220);
    assert_eq!(shown.held(), 50);

    shown.tester.send_input(Input::Select(ItemId(5)));

    wait_until("the article", || shown.selected() == Some(ItemId(5)));
    assert!(
        shown.held() >= 216,
        "the pages up to it came: {}",
        shown.held()
    );
    let outputs = shown.outputs();
    assert!(
        matches!(
            outputs.as_slice(),
            [Output::Selected(Some(OpenItem { id: ItemId(5), .. }))]
        ),
        "told once: {outputs:?}"
    );
}

#[gtk::test]
fn an_article_that_the_core_has_not_brought_yet_is_remembered_and_chosen_when_its_row_comes() {
    let shown = open_articles(3);
    // The undo's event is on its way: the core does not know the article yet
    // as far as this list is concerned.
    let mut later = shown.tester.model().listing.held().rows()[0].clone();
    later.item.id = ItemId(99);
    later.item.title = Some("The one that came back".to_owned());
    later.item.saved_at = jiff::Timestamp::from_second(500).expect("a time");

    shown.tester.send_input(Input::Select(ItemId(99)));
    shown.tester.process_events();
    assert_eq!(shown.selected(), None);

    shown.change_world(|world| world.insert(0, later));
    shown.changed(&[99]);

    wait_until("the row", || shown.selected() == Some(ItemId(99)));
}

#[gtk::test]
fn an_article_that_does_not_belong_in_the_section_is_forgotten_and_not_chosen_later() {
    let shown = open(Fixture::with_library(), INBOX);
    shown.wait_for_titles(&[
        sample::DOCUMENT,
        sample::NO_TEXT_TO_SHOW,
        sample::FAVORITE_ON_THE_WAY,
        sample::PLAIN,
    ]);
    // Article 3 is in the Archive.
    shown.tester.send_input(Input::Select(ItemId(3)));
    shown.tester.process_events();
    wait_until("the answer", || shown.tester.model().wanted.is_none());

    shown.changed(&[3]);
    shown.tester.process_events();

    assert_eq!(shown.selected(), None);
}

#[gtk::test]
fn choosing_another_row_while_an_article_is_wanted_gives_the_wanted_one_up() {
    let shown = open_articles(220);
    let gate = shown.script.on.item.hold();
    shown.tester.send_input(Input::Select(ItemId(5)));
    wait_until("the question", || gate.waiting() == 1);

    // The person chooses a row while the core is still thinking.
    shown.tester.model().rows.choose(0);
    shown.tester.process_events();
    assert!(shown.tester.model().wanted.is_none());
    let row = shown
        .script
        .world
        .lock()
        .expect("a lock")
        .iter()
        .find(|row| row.item.id == ItemId(5))
        .expect("a row")
        .clone();
    gate.answer(row);

    crate::testing::display::run_for(std::time::Duration::from_millis(300));
    assert_eq!(selected_title(&shown).as_deref(), Some("Article 220"));
    assert_eq!(
        shown.script.on.list.times(),
        1,
        "no page was asked for an article that is not wanted"
    );
}

// --- A selection that does not jump --------------------------------------------

#[gtk::test]
fn a_row_above_the_chosen_one_that_leaves_does_not_move_the_choice_and_nothing_is_told() {
    let shown = open_articles(5);
    shown.tester.model().rows.select(3, false);
    shown.outputs();
    assert_eq!(selected_title(&shown).as_deref(), Some("Article 2"));

    shown.change_world(|world| world.retain(|row| row.item.id != ItemId(5)));
    shown.removed(&[5]);

    shown.wait_for_rows(4);
    shown.tester.process_events();
    assert_eq!(selected_title(&shown).as_deref(), Some("Article 2"));
    assert_eq!(shown.tester.model().rows.selected(), Some(2));
    assert!(
        shown.outputs().is_empty(),
        "the same article: nothing to tell"
    );
}

#[gtk::test]
fn rows_that_leave_above_what_is_on_screen_do_not_move_what_is_read() {
    let shown = open_articles(40);
    let adjustment = shown.tester.model().rows.scroll.vadjustment();
    adjustment.set_value(adjustment.upper() / 3.0);
    wait_until("the scroll", || {
        shown
            .titles()
            .first()
            .is_some_and(|first| first != "Article 40")
    });
    crate::testing::display::run_for(std::time::Duration::from_millis(100));
    let first = shown.titles()[0].clone();
    let first_id: i64 = first
        .trim_start_matches("Article ")
        .parse()
        .expect("a number");
    let top = |shown: &Shown| {
        shown
            .row(&first)
            .compute_bounds(&shown.window)
            .map(|bounds| bounds.y())
    };
    let before = top(&shown).expect("a place");

    // Three that were above it, newer ones, leave.
    let leaving = [40, 39, 38];
    shown.change_world(|world| world.retain(|row| !leaving.contains(&row.item.id.0)));
    shown.removed(&leaving);
    wait_until("the rows to go", || shown.held() == 37);
    crate::testing::display::run_for(std::time::Duration::from_millis(100));

    assert!(first_id < 38);
    assert_eq!(shown.titles()[0], first, "the same article at the top");
    let after = top(&shown).expect("a place");
    assert!(
        (after - before).abs() < 1.0,
        "it moved from {before} to {after}"
    );
}

#[gtk::test]
fn the_chosen_row_that_leaves_gives_the_choice_to_the_next_one_and_tells_it_once() {
    let shown = open_articles(5);
    shown.tester.model().rows.select(1, false);
    shown.outputs();

    shown.change_world(|world| world.retain(|row| row.item.id != ItemId(4)));
    shown.removed(&[4]);

    wait_until("the next row", || {
        selected_title(&shown).as_deref() == Some("Article 3")
    });
    let outputs = shown.outputs();
    assert!(
        matches!(
            outputs.as_slice(),
            [Output::Selected(Some(OpenItem { id: ItemId(3), .. }))]
        ),
        "{outputs:?}"
    );
}

#[gtk::test]
fn the_last_row_that_leaves_gives_the_choice_to_the_one_before_and_the_only_row_to_nobody() {
    let shown = open_articles(2);
    shown.tester.model().rows.select(1, false);
    shown.outputs();

    shown.change_world(|world| world.retain(|row| row.item.id != ItemId(1)));
    shown.removed(&[1]);
    wait_until("the one before", || {
        selected_title(&shown).as_deref() == Some("Article 2")
    });

    shown.change_world(Vec::clear);
    shown.removed(&[2]);
    wait_until("nobody", || shown.selected().is_none());
    let outputs = shown.outputs();
    assert!(
        matches!(
            outputs.as_slice(),
            [
                Output::Selected(Some(_)),
                Output::Selected(None),
                Output::Empty(true)
            ]
        ),
        "{outputs:?}"
    );
}

#[gtk::test]
fn an_article_saved_again_goes_up_and_keeps_the_choice_with_no_jump_and_no_second_word() {
    let shown = open_articles(5);
    // Article 2 is chosen, then saved again: it leaves its place and comes back
    // at the top.
    shown.tester.model().rows.select(3, false);
    shown.outputs();
    shown.change_world(|world| {
        let mut row = world
            .iter()
            .find(|row| row.item.id == ItemId(2))
            .expect("a row")
            .clone();
        world.retain(|other| other.item.id != ItemId(2));
        row.item.saved_at = jiff::Timestamp::from_second(900).expect("a time");
        world.insert(0, row);
    });
    shown.changed(&[2]);

    wait_until("the row at the top", || {
        shown
            .tester
            .model()
            .listing
            .held()
            .rows()
            .first()
            .is_some_and(|row| row.item.id == ItemId(2))
    });
    shown.tester.process_events();
    assert_eq!(shown.tester.model().rows.selected(), Some(0));
    assert_eq!(selected_title(&shown).as_deref(), Some("Article 2"));
    assert!(shown.outputs().is_empty(), "the same article, still chosen");
}

#[gtk::test]
fn a_row_that_changes_is_drawn_again_where_it_is_and_the_others_and_the_choice_stay() {
    let shown = open_articles(5);
    shown.tester.model().rows.select(2, false);
    shown.outputs();
    let before = shown.on_screen();

    shown.change_world(|world| {
        world
            .iter_mut()
            .find(|row| row.item.id == ItemId(3))
            .expect("a row")
            .item
            .liked = true;
    });
    shown.changed(&[3]);

    wait_until("the star", || star_is_shown(&shown.row("Article 3")));
    assert_eq!(shown.on_screen(), before, "no row was made again");
    let outputs = shown.outputs();
    assert!(
        matches!(
            outputs.as_slice(),
            [Output::Updated(OpenItem {
                id: ItemId(3),
                liked: true,
                ..
            })]
        ),
        "the reader learns the change and keeps its place: {outputs:?}"
    );
}

#[gtk::test]
fn an_article_that_the_window_says_left_gives_the_choice_to_the_next_row_at_once() {
    let shown = open_articles(5);
    shown.tester.model().rows.select(2, false);
    shown.outputs();

    shown.tester.send_input(Input::Left(ItemId(3)));

    wait_until("the next", || {
        selected_title(&shown).as_deref() == Some("Article 2")
    });
    assert_eq!(shown.held(), 5, "the row goes when the core says so");
    assert!(
        matches!(
            shown.outputs().as_slice(),
            [Output::Selected(Some(OpenItem { id: ItemId(2), .. }))]
        ),
        "told once"
    );
}

/// An article that an undo brought back is told to have left by news that is
/// older than the undo (TAR-080): the list moves on, as it does for any
/// article that left, and asks the core where the article is.
fn brought_back_and_told_to_have_left() -> Shown {
    let shown = open_articles(5);
    shown.tester.send_input(Input::Select(ItemId(3)));
    wait_until("the article", || shown.selected() == Some(ItemId(3)));
    shown.outputs();
    shown.tester.send_input(Input::Left(ItemId(3)));
    wait_until("the next", || shown.selected() == Some(ItemId(2)));
    shown
}

#[gtk::test]
fn an_article_that_an_undo_brought_back_and_was_told_to_have_left_is_chosen_again_at_once() {
    let shown = brought_back_and_told_to_have_left();

    wait_until("the article back", || shown.selected() == Some(ItemId(3)));
    assert_eq!(selected_title(&shown).as_deref(), Some("Article 3"));
}

#[gtk::test]
fn a_person_who_chooses_another_row_after_the_departure_of_an_undone_article_is_not_pulled_back() {
    let shown = open_articles(5);
    shown.tester.send_input(Input::Select(ItemId(3)));
    wait_until("the article", || shown.selected() == Some(ItemId(3)));
    let gate = shown.script.on.item.hold();
    shown.tester.send_input(Input::Left(ItemId(3)));
    wait_until("the question", || gate.waiting() == 1);

    // The person chooses a row while the core is still thinking.
    shown.tester.model().rows.choose(0);
    shown.tester.process_events();
    assert!(shown.tester.model().wanted.is_none());
    let row = shown
        .script
        .world
        .lock()
        .expect("a lock")
        .iter()
        .find(|row| row.item.id == ItemId(3))
        .expect("a row")
        .clone();
    gate.answer(row);
    shown.changed(&[3]);

    crate::testing::display::run_for(std::time::Duration::from_millis(300));
    assert_eq!(selected_title(&shown).as_deref(), Some("Article 5"));
}

#[gtk::test]
fn an_undone_article_that_is_told_to_have_left_and_is_not_of_the_section_leaves_no_wish_behind() {
    let shown = open_articles(5);
    shown.tester.send_input(Input::Select(ItemId(3)));
    wait_until("the article", || shown.selected() == Some(ItemId(3)));
    // The core says that it is in the Archive.
    shown.change_world(|world| {
        world
            .iter_mut()
            .find(|row| row.item.id == ItemId(3))
            .expect("a row")
            .item
            .archived = true;
    });
    shown.tester.send_input(Input::Left(ItemId(3)));
    wait_until("the next", || shown.selected() == Some(ItemId(2)));
    wait_until("the answer", || shown.tester.model().wanted.is_none());

    shown.changed(&[3]);
    crate::testing::display::run_for(std::time::Duration::from_millis(300));

    assert_eq!(selected_title(&shown).as_deref(), Some("Article 2"));
}

// --- The orders of the news around an Undo (TAR-080) --------------------------

/// Archives or brings back an article in what the core would say.
fn archive_in_the_world(shown: &Shown, item: i64, archived: bool) {
    shown.change_world(|world| {
        world
            .iter_mut()
            .find(|row| row.item.id == ItemId(item))
            .expect("a row")
            .item
            .archived = archived;
    });
}

/// The row of an article as the core says it now.
fn row_in_the_world(shown: &Shown, item: i64) -> lectern_core::facade::row::Row {
    shown
        .script
        .world
        .lock()
        .expect("a lock")
        .iter()
        .find(|row| row.item.id == ItemId(item))
        .expect("a row")
        .clone()
}

/// The reading that said that the article left comes after the Undo has put
/// its row back, and the row is chosen: the article stays chosen.
#[gtk::test]
fn an_old_left_does_not_take_the_choice_from_an_undone_article_whose_row_is_back() {
    let shown = open_articles(5);
    shown.tester.model().rows.choose(2);
    archive_in_the_world(&shown, 3, true);
    shown.changed(&[3]);
    wait_until("the article gone", || {
        shown.selected() == Some(ItemId(2)) && shown.held() == 4
    });
    archive_in_the_world(&shown, 3, false);
    shown.tester.send_input(Input::Select(ItemId(3)));
    shown.changed(&[3]);
    wait_until("the article back", || {
        shown.selected() == Some(ItemId(3)) && shown.held() == 5
    });

    shown.tester.send_input(Input::Left(ItemId(3)));
    crate::testing::display::settle();

    assert_eq!(selected_title(&shown).as_deref(), Some("Article 3"));
}

/// The same reading comes before the row is back: the wish for the article is
/// not forgotten.
#[gtk::test]
fn an_old_left_before_the_row_of_an_undone_article_is_back_does_not_forget_it() {
    let shown = open_articles(5);
    shown.tester.model().rows.choose(2);
    archive_in_the_world(&shown, 3, true);
    shown.changed(&[3]);
    wait_until("the article gone", || {
        shown.selected() == Some(ItemId(2)) && shown.held() == 4
    });
    archive_in_the_world(&shown, 3, false);
    shown.tester.send_input(Input::Select(ItemId(3)));
    shown.tester.process_events();

    shown.tester.send_input(Input::Left(ItemId(3)));
    crate::testing::display::settle();
    shown.changed(&[3]);
    wait_until("the row", || shown.held() == 5);
    crate::testing::display::settle();

    assert_eq!(selected_title(&shown).as_deref(), Some("Article 3"));
}

/// Archived 4, then 3; both taken back, and the news of 3 is late: the one
/// that was undone last is the one that ends chosen.
#[gtk::test]
fn two_undos_in_a_row_end_on_the_last_article_undone_when_the_departure_of_the_first_is_late() {
    let shown = open_articles(5);
    shown.tester.model().rows.choose(1);
    archive_in_the_world(&shown, 4, true);
    shown.changed(&[4]);
    wait_until("4 gone", || {
        shown.selected() == Some(ItemId(3)) && shown.held() == 4
    });
    // The answer about 3 is held, as it was when it was asked.
    let news = shown.script.on.rows.hold();
    archive_in_the_world(&shown, 3, true);
    let gone = row_in_the_world(&shown, 3);
    shown.changed(&[3]);
    wait_until("the question", || news.arrived() == 1);

    // Both are taken back, the last one is 4.
    archive_in_the_world(&shown, 3, false);
    shown.tester.send_input(Input::Select(ItemId(3)));
    archive_in_the_world(&shown, 4, false);
    shown.tester.send_input(Input::Select(ItemId(4)));
    shown.tester.process_events();
    assert!(news.answer(vec![gone]));
    crate::testing::display::settle();
    news.open();
    shown.changed(&[3]);
    shown.changed(&[4]);
    wait_until("the rows", || shown.held() == 5);
    crate::testing::display::settle();

    assert_eq!(selected_title(&shown).as_deref(), Some("Article 4"));
}

/// J right behind the departure is the person's, and it is not undone.
#[gtk::test]
fn j_right_behind_the_departure_of_an_undone_article_is_not_taken_back() {
    let shown = open_articles(5);
    shown.tester.send_input(Input::Select(ItemId(3)));
    wait_until("the article", || shown.selected() == Some(ItemId(3)));
    let gate = shown.script.on.item.hold();

    shown.tester.send_input(Input::Left(ItemId(3)));
    shown.tester.send_input(Input::Action(Id::NextItem));
    wait_until("the question", || gate.waiting() == 1);
    wait_until("J", || shown.selected() == Some(ItemId(1)));
    gate.answer(row_in_the_world(&shown, 3));
    crate::testing::display::settle();

    assert_eq!(selected_title(&shown).as_deref(), Some("Article 1"));
}

/// End pressed while the core says where an article is: the answer is for that
/// article only, and End is still wanted.
#[gtk::test]
fn an_end_pressed_while_the_core_says_where_an_article_is_is_not_forgotten() {
    let shown = open_articles(120);
    shown.tester.send_input(Input::Select(ItemId(118)));
    wait_until("the article", || shown.selected() == Some(ItemId(118)));
    archive_in_the_world(&shown, 118, true);
    let _pages = shown.script.on.list.hold();
    let gate = shown.script.on.item.hold();
    shown.tester.send_input(Input::Left(ItemId(118)));
    wait_until("the question", || gate.waiting() == 1);

    shown.tester.send_input(Input::End);
    shown.tester.process_events();
    gate.answer(row_in_the_world(&shown, 118));
    crate::testing::display::settle();

    assert!(
        matches!(shown.tester.model().wanted, Some(Wanted::Last)),
        "End was forgotten"
    );
}

/// What the person does with the article after the Undo is not an Undo: it is
/// archived again, or deleted, by the event and by the reading, and nothing
/// is waited for afterwards.
#[gtk::test]
fn an_undone_article_that_is_archived_or_deleted_again_leaves_no_wish_behind() {
    for (deleted, left_first) in [(false, true), (false, false), (true, true), (true, false)] {
        let shown = open_articles(5);
        shown.tester.send_input(Input::Select(ItemId(3)));
        wait_until("the article", || shown.selected() == Some(ItemId(3)));
        crate::testing::display::settle();
        if deleted {
            shown.change_world(|world| world.retain(|row| row.item.id != ItemId(3)));
        } else {
            archive_in_the_world(&shown, 3, true);
        }
        if left_first {
            shown.tester.send_input(Input::Left(ItemId(3)));
        }
        if deleted {
            shown.removed(&[3]);
        } else {
            shown.changed(&[3]);
        }
        wait_until("the row gone", || shown.held() == 4);
        wait_until("the answer", || shown.tester.model().wanted.is_none());
        crate::testing::display::settle();
        assert_eq!(
            selected_title(&shown).as_deref(),
            Some("Article 2"),
            "{deleted} {left_first}"
        );

        // The phone brings it back much later: nobody asked for it.
        if deleted {
            continue;
        }
        archive_in_the_world(&shown, 3, false);
        shown.changed(&[3]);
        wait_until("the row", || shown.held() == 5);
        crate::testing::display::settle();
        assert_eq!(selected_title(&shown).as_deref(), Some("Article 2"));
    }
}

#[gtk::test]
fn what_the_core_says_right_after_a_choice_does_not_take_the_choice_back() {
    let shown = open_articles(5);
    shown.tester.model().rows.select(2, false);
    shown.outputs();

    // In one go, before the view has told the list of its new choice: J, and
    // then an article that left, each with news of something else behind it.
    shown.tester.send_input(Input::Action(Id::NextItem));
    shown.tester.send_input(Input::Core(Event::Tags));
    wait_until("J", || shown.selected() == Some(ItemId(2)));
    shown.tester.send_input(Input::Left(ItemId(2)));
    shown.tester.send_input(Input::Core(Event::Tags));
    wait_until("the next", || shown.selected() == Some(ItemId(1)));
    ms(100);

    assert_eq!(selected_title(&shown).as_deref(), Some("Article 1"));
    let told: Vec<_> = shown
        .outputs()
        .into_iter()
        .map(|output| match output {
            Output::Selected(open) => open.map(|open| open.id),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(told, [Some(ItemId(2)), Some(ItemId(1))]);
}

// --- Sections --------------------------------------------------------------------

#[gtk::test]
fn another_section_drops_the_rows_and_the_choice_and_says_so() {
    let shown = open(Fixture::with_library(), INBOX);
    shown.wait_for_titles(&[
        sample::DOCUMENT,
        sample::NO_TEXT_TO_SHOW,
        sample::FAVORITE_ON_THE_WAY,
        sample::PLAIN,
    ]);
    shown.tester.model().rows.select(0, false);
    shown.outputs();

    shown.tester.send_input(Input::Show {
        view: View::Archive,
        name: "Archive".to_owned(),
    });

    shown.wait_for_titles(&[
        sample::ARCHIVED_FAVORITE_ONLY_HERE,
        sample::NOT_DOWNLOADED,
        sample::FINISHED_LONG_TITLE,
    ]);
    assert_eq!(shown.selected(), None);
    let outputs = shown.outputs();
    assert!(
        matches!(outputs.as_slice(), [Output::Selected(None)]),
        "{outputs:?}"
    );
}

#[gtk::test]
fn the_same_section_called_again_keeps_its_rows_and_only_a_new_name_changes_the_title() {
    let shown = open_articles(5);
    shown.tester.model().rows.select(1, false);
    shown.outputs();
    let asked = shown.script.on.list.times();

    shown.tester.send_input(Input::Show {
        view: INBOX,
        name: "Inbox".to_owned(),
    });
    shown.tester.send_input(Input::Name("Renamed".to_owned()));
    shown.tester.process_events();

    assert_eq!(shown.tester.model().heading().0, "Renamed");
    assert_eq!(shown.selected(), Some(ItemId(4)));
    assert_eq!(
        shown.script.on.list.times(),
        asked,
        "nothing was asked again"
    );
    assert!(shown.outputs().is_empty());
}

// --- Pages ------------------------------------------------------------------------

#[gtk::test]
fn the_list_grows_by_pages_as_the_person_scrolls_and_stops_when_it_is_whole() {
    let shown = open_articles(120);
    assert_eq!(shown.held(), 50);
    let adjustment = shown.tester.model().rows.scroll.vadjustment();

    adjustment.set_value(adjustment.upper());
    wait_until("the second page", || shown.held() == 100);
    // The new rows are laid out before the person can scroll over them.
    let before = adjustment.upper();
    wait_until("the layout of the second page", || {
        adjustment.upper() > before
    });
    adjustment.set_value(adjustment.upper());
    wait_until("the third page", || shown.held() == 120);
    let before = adjustment.upper();
    wait_until("the layout of the third page", || {
        adjustment.upper() > before
    });
    adjustment.set_value(adjustment.upper());
    shown.tester.process_events();
    assert_eq!(shown.held(), 120);
    assert_eq!(
        shown.script.on.list.times(),
        3,
        "the first page and two more"
    );
}

#[gtk::test]
fn a_page_goes_into_the_store_as_one_change_so_the_view_lays_out_once() {
    let shown = open_articles(120);
    let changes = Rc::new(Cell::new(0_u32));
    shown
        .tester
        .model()
        .rows
        .view()
        .model()
        .expect("a model")
        .connect_items_changed({
            let changes = Rc::clone(&changes);
            move |_, _, removed, added| {
                assert_eq!(removed, 0);
                assert_eq!(added, 50, "the whole page");
                changes.set(changes.get() + 1);
            }
        });

    let adjustment = shown.tester.model().rows.scroll.vadjustment();
    adjustment.set_value(adjustment.upper());
    wait_until("the second page", || shown.held() == 100);

    assert_eq!(changes.get(), 1);
}

#[gtk::test]
fn the_end_being_near_asks_for_one_page_at_a_time_however_often_the_view_says_so() {
    let shown = open_articles(120);
    let gate = shown.script.on.list.hold();
    let scroll = shown.tester.model().rows.scroll.clone();

    for _ in 0..5 {
        scroll.vadjustment().set_value(scroll.vadjustment().upper());
        shown.tester.send_input(Input::More);
    }
    shown.tester.process_events();

    assert_eq!(gate.waiting(), 1, "one question, not five");
}

#[gtk::test]
fn a_page_does_not_wait_on_the_screen_while_the_core_is_slow() {
    let shown = open_articles(120);
    let gate = shown.script.on.list.hold();
    shown.tester.send_input(Input::More);
    shown.tester.process_events();
    assert_eq!(gate.waiting(), 1);

    // The screen answers while it waits: a row chosen is told at once.
    shown.tester.model().rows.select(1, false);
    assert!(
        matches!(shown.outputs().as_slice(), [Output::Selected(Some(_))]),
        "the screen is not stopped by the core"
    );
    drop(gate);
}

// --- Empty states -------------------------------------------------------------

impl Shown {
    fn empty_page(&self) -> adw::StatusPage {
        crate::testing::widget_inspection::find_descendant_by_type::<adw::StatusPage>(
            &self.tester.model().empty_page,
        )
        .expect("a status page")
    }

    fn wait_for_empty(&self) -> adw::StatusPage {
        wait_until("the empty state", || self.pane_page() == "empty");
        self.empty_page()
    }
}

fn buttons(page: &adw::StatusPage) -> Vec<(String, String)> {
    crate::testing::widget_inspection::find_all_descendants_by_type::<gtk::Button>(page)
        .iter()
        .map(|button| {
            (
                button.label().map_or_default(|label| label.to_string()),
                button.action_name().map_or_default(|name| name.to_string()),
            )
        })
        .collect()
}

#[gtk::test]
fn a_library_with_nothing_says_so_and_offers_to_save_an_article_and_to_connect_instapaper() {
    let shown = open(Fixture::new(), INBOX);

    let page = shown.wait_for_empty();

    assert_eq!(page.title(), "Nothing to Read Yet");
    assert_eq!(
        page.description().as_deref(),
        Some("Save articles from the web to read them here, even offline.")
    );
    assert_eq!(page.icon_name().as_deref(), Some("user-bookmarks-symbolic"));
    assert_eq!(
        buttons(&page),
        [
            ("Save an Article…".to_owned(), "win.save-article".to_owned()),
            (
                "Connect Instapaper…".to_owned(),
                "win.connect-instapaper".to_owned()
            ),
        ]
    );
}

#[gtk::test]
fn with_an_account_connected_the_first_run_offers_only_to_save_an_article() {
    let shown = open(Fixture::new(), INBOX);
    shown.wait_for_empty();

    shown.connect_account();

    wait_until("the page without the second button", || {
        buttons(&shown.empty_page()).len() == 1
    });
    assert_eq!(buttons(&shown.empty_page())[0].1, "win.save-article");
}

#[gtk::test]
fn an_inbox_read_to_the_end_is_all_caught_up_and_not_the_first_run() {
    let shown = open(Fixture::with_library(), INBOX);
    shown.wait_for_titles(&[
        sample::DOCUMENT,
        sample::NO_TEXT_TO_SHOW,
        sample::FAVORITE_ON_THE_WAY,
        sample::PLAIN,
    ]);

    shown.change_world(|world| {
        world.retain(|row| row.item.archived || row.item.folder_id.is_some());
    });
    shown.removed(&[9, 7, 2, 1]);

    let page = shown.wait_for_empty();
    assert_eq!(page.title(), "All Caught Up");
    assert_eq!(page.icon_name().as_deref(), Some("object-select-symbolic"));
    assert!(buttons(&page).is_empty());
}

#[gtk::test]
fn the_empty_favorites_and_the_empty_archive_say_what_to_do() {
    let favorites = open(Fixture::with_articles(3), View::Liked);
    let page = favorites.wait_for_empty();
    assert_eq!(page.title(), "No Favorites Yet");
    assert_eq!(
        page.description().as_deref(),
        Some(
            "Mark an article with the star, or press L, and it appears here, wherever it is kept."
        )
    );
    drop(favorites);

    let archive = open(Fixture::with_articles(3), View::Archive);
    let page = archive.wait_for_empty();
    assert_eq!(page.title(), "The Archive Is Empty");
    assert_eq!(page.icon_name().as_deref(), Some("box-symbolic"));
}

#[gtk::test]
fn an_empty_folder_and_an_empty_tag_are_named_in_plain_text_whatever_the_name_holds() {
    let folder = open(Fixture::with_articles(1), View::Folder(FolderId(77)));
    folder
        .tester
        .send_input(Input::Name("Tom & Jerry <b>".to_owned()));
    let page = folder.wait_for_empty();
    assert_eq!(page.title(), "Tom & Jerry <b> Is Empty");
    assert_eq!(
        page.description().as_deref(),
        Some("Move articles here from their menu, or drag them onto the folder.")
    );
    drop(folder);

    let tag = open(Fixture::with_articles(1), View::Tag(TagId(77)));
    tag.tester.send_input(Input::Name("R&D".to_owned()));
    let page = tag.wait_for_empty();
    assert_eq!(page.title(), "No Articles Tagged “R&D”");
    assert_eq!(page.icon_name().as_deref(), Some("tag-symbolic"));
}

#[gtk::test]
fn a_folder_only_in_lectern_says_so_when_an_account_is_connected_and_not_before() {
    let fixture = Fixture::with_library();
    let kept_here = fixture.folder(sample::KEPT_HERE).id;
    let shown = open(fixture, View::Folder(kept_here));
    shown.tester.send_input(Input::Name("Kept here".to_owned()));
    shown.wait_for_titles(&[sample::ONLY_HERE_IN_A_FOLDER]);
    shown.change_world(|world| world.retain(|row| row.item.folder_id != Some(kept_here)));
    shown.removed(&[5]);
    let page = shown.wait_for_empty();
    assert_eq!(
        page.description().as_deref(),
        Some("Move articles here from their menu, or drag them onto the folder.")
    );

    shown.connect_account();

    wait_until("the note", || {
        shown.empty_page().description().as_deref()
            == Some("Move articles here from their menu, or drag them onto the folder. It is only in Lectern, so articles on Instapaper cannot go in.")
    });
}

#[gtk::test]
fn no_empty_state_shows_while_the_first_rows_are_on_their_way() {
    let fixture = Fixture::new();
    start_application();
    let (core, script) = fixture.scripted();
    let gate = script.on.list.hold();
    let (toasts, _notices) = Notices::collect();
    let tester = ComponentTester::<List>::launch_keeping(
        Init {
            view: INBOX,
            area: Area::ToRead,
            services: Services { core, toasts },
        },
        fixture,
    );
    wait_until("the question", || gate.waiting() == 1);
    tester.process_events();
    assert_eq!(
        tester.model().pages.visible_child_name().as_deref(),
        Some("rows"),
        "not 'Nothing to Read Yet' before it is known"
    );

    gate.answer(Page {
        rows: Vec::new(),
        next: None,
    });

    wait_until("the empty state", || {
        tester.model().pages.visible_child_name().as_deref() == Some("empty")
    });
}

// --- A failed load ------------------------------------------------------------

#[gtk::test]
fn a_failed_reload_is_a_line_over_the_list_and_a_toast_the_rows_stay_and_try_again_loads() {
    let shown = open_articles(3);
    shown.script.on.list.fail(FacadeError::Offline);
    shown.say(Event::Reload);

    shown.notices.wait_for(1);
    let sentence = words::sentence(&FacadeError::Offline);
    assert_eq!(shown.notices.all(), [Notice::plain(sentence.clone())]);
    wait_until("the line", || shown.tester.model().banner.is_revealed());
    assert_eq!(shown.tester.model().banner.title(), sentence);
    assert_eq!(shown.held(), 3, "a failure does not empty the list");

    shown.tester.send_input(Input::Retry);

    wait_until("the line to go", || {
        !shown.tester.model().banner.is_revealed()
    });
    assert_eq!(shown.held(), 3);
}

/// Scrolls to the end, again and again, until every row of `count` is held.
/// Whether they came.
fn scrolled_to_the_whole(shown: &Shown, count: usize) -> bool {
    let adjustment = shown.tester.model().rows.scroll.vadjustment();
    for _ in 0..200 {
        adjustment.set_value(adjustment.value() - 900.0);
        ms(10);
        adjustment.set_value(adjustment.upper());
        ms(10);
        if shown.held() == count {
            return true;
        }
    }
    false
}

#[gtk::test]
fn when_the_line_of_a_failed_page_goes_the_pages_come_again() {
    // What makes the line go with nobody asking for it: a sync that says no
    // article by name, and rows that fail and are loaded again whole.
    for rows_fail in [false, true] {
        let shown = open_articles(120);
        shown.script.on.list.fail(FacadeError::Offline);
        let adjustment = shown.tester.model().rows.scroll.vadjustment();
        adjustment.set_value(adjustment.upper());
        wait_until("the line", || shown.tester.model().failure.is_some());
        assert!(shown.held() < 120);

        if rows_fail {
            shown.script.on.rows.fail(FacadeError::Offline);
            shown.changed(&[120]);
        } else {
            shown.say(Event::Articles(Articles::Unknown));
        }
        wait_until("the line to go", || shown.tester.model().failure.is_none());

        assert!(
            scrolled_to_the_whole(&shown, 120),
            "rows failed: {rows_fail}, {} held",
            shown.held()
        );
    }
}

#[gtk::test]
fn when_an_old_page_takes_the_line_of_a_failed_reload_the_pages_come_again() {
    let shown = open_articles(120);
    let gate = shown.script.on.list.hold();
    let adjustment = shown.tester.model().rows.scroll.vadjustment();
    adjustment.set_value(adjustment.upper());
    wait_until("the page asked for", || gate.waiting() == 1);
    gate.open();
    shown.script.on.list.fail(FacadeError::Offline);
    shown.say(Event::Reload);
    wait_until("the line", || shown.tester.model().failure.is_some());

    // The reload had given it up, and it comes all the same.
    assert!(gate.answer(Page {
        rows: Vec::new(),
        next: None,
    }));
    wait_until("the line to go", || shown.tester.model().failure.is_none());

    assert!(scrolled_to_the_whole(&shown, 120), "{} held", shown.held());
}

// --- The keyboard, the header's first button, Enter on a row ---------------------------

/// The title of the row that has the keyboard, if one has.
fn row_with_the_keyboard(shown: &Shown) -> Option<String> {
    // The keyboard is on the item of the view, which holds the row.
    let focus = gtk::prelude::GtkWindowExt::focus(&shown.window)?;
    find_all_descendants_by_css_class(&focus, "list-row")
        .first()
        .and_then(|row| text(row, "list-title"))
}

/// Puts the keyboard on the Main Menu, outside the list. In the test the menu
/// has nothing in it, and a button with no menu does not take the keyboard.
fn keyboard_on_the_main_menu(shown: &Shown) -> gtk::MenuButton {
    let menu = shown.tester.model().main_menu.clone();
    let model = gtk::gio::Menu::new();
    model.append(Some("Something"), Some("win.something"));
    menu.set_menu_model(Some(&model));
    assert!(menu.first_child().expect("the toggle").grab_focus());
    menu
}

#[gtk::test]
fn the_keyboard_goes_to_the_first_row_as_soon_as_the_rows_are_there() {
    let shown = open(Fixture::with_articles(30), INBOX);
    shown.tester.send_input(Input::Focus);
    wait_until("the rows", || shown.held() > 0);

    wait_until("the keyboard on the first row", || {
        row_with_the_keyboard(&shown).as_deref() == Some("Article 30")
    });
    assert_eq!(shown.selected(), None, "the keyboard chooses nothing");
    shown.outputs();
    press(gtk::gdk::Key::Down, gtk::gdk::ModifierType::empty());
    ms(100);
    assert_eq!(
        selected_title(&shown).as_deref(),
        Some("Article 30"),
        "the first Down chooses the row that has the keyboard"
    );
    press(gtk::gdk::Key::Down, gtk::gdk::ModifierType::empty());
    ms(100);
    assert_eq!(selected_title(&shown).as_deref(), Some("Article 29"));
}

#[gtk::test]
fn the_keyboard_goes_to_the_chosen_row_when_there_is_one() {
    let shown = open_articles(60);
    shown.tester.send_input(Input::Select(ItemId(20)));
    wait_until("the choice", || shown.selected() == Some(ItemId(20)));
    shown.tester.model().rows.view().grab_focus();
    gtk::prelude::GtkWindowExt::set_focus(&shown.window, None::<&gtk::Widget>);

    shown.tester.send_input(Input::Focus);

    wait_until("the keyboard on the chosen row", || {
        row_with_the_keyboard(&shown).as_deref() == Some("Article 20")
    });
    assert_eq!(shown.selected(), Some(ItemId(20)));
}

#[gtk::test]
fn the_keyboard_is_not_taken_from_where_the_person_put_it() {
    let shown = open(Fixture::with_articles(30), INBOX);
    shown.tester.send_input(Input::Focus);
    shown.tester.process_events();
    // The person goes to the Main Menu before the rows come.
    let menu = keyboard_on_the_main_menu(&shown);
    wait_until("the rows", || shown.held() > 0);
    ms(300);

    let focus = gtk::prelude::GtkWindowExt::focus(&shown.window).expect("a focus");
    assert!(focus.is_ancestor(&menu) || focus == *menu.upcast_ref::<gtk::Widget>());
    assert!(shown.tester.model().focus_wanted.is_none(), "forgotten");
}

#[gtk::test]
fn the_keyboard_that_the_scrolled_area_took_by_itself_is_not_the_persons_choice() {
    let shown = open(Fixture::with_articles(30), INBOX);
    keyboard_on_the_main_menu(&shown);
    shown.tester.send_input(Input::Focus);
    shown.tester.process_events();
    // The toolkit puts the keyboard in the list, no person did.
    shown.tester.model().rows.view().grab_focus();
    wait_until("the rows", || shown.held() > 0);

    wait_until("the keyboard on the first row", || {
        row_with_the_keyboard(&shown).as_deref() == Some("Article 30")
    });
}

#[gtk::test]
fn an_empty_list_gives_the_keyboard_to_the_button_of_its_empty_state() {
    let shown = open(Fixture::new(), INBOX);
    // The window answers the actions of the buttons; a button whose action
    // nobody answers is not sensitive and takes no keyboard.
    let actions = gtk::gio::SimpleActionGroup::new();
    for name in ["save-article", "connect-instapaper"] {
        gtk::gio::prelude::ActionMapExt::add_action(
            &actions,
            &gtk::gio::SimpleAction::new(name, None),
        );
    }
    shown.window.insert_action_group("win", Some(&actions));
    // Nowhere: the toolkit may have given the keyboard to a button by itself.
    gtk::prelude::GtkWindowExt::set_focus(&shown.window, None::<&gtk::Widget>);
    shown.tester.send_input(Input::Focus);
    shown.wait_for_empty();

    wait_until("the keyboard on a button of the empty state", || {
        gtk::prelude::GtkWindowExt::focus(&shown.window).is_some_and(|widget| {
            widget.is::<gtk::Button>() && widget.is_ancestor(&shown.empty_page())
        })
    });
}

#[gtk::test]
fn the_header_starts_with_toggle_sidebar_when_wide_and_with_back_when_narrow() {
    let shown = open_articles(3);
    let model = shown.tester.model();
    let (toggle, back) = (model.toggle_sidebar.clone(), model.back.clone());
    drop(model);

    assert!(toggle.is_visible() && !back.is_visible());
    assert_eq!(toggle.icon_name().as_deref(), Some("sidebar-show-symbolic"));
    assert_eq!(toggle.action_name().as_deref(), Some("win.toggle-sidebar"));
    assert!(toggle
        .tooltip_markup()
        .is_some_and(|tip| tip.contains("Toggle Sidebar")));
    assert!(toggle.ancestor(adw::HeaderBar::static_type()).is_some());

    shown.tester.send_input(Input::Layout(Layout::Pages));
    shown.tester.process_events();
    assert!(!toggle.is_visible() && back.is_visible());
    assert_eq!(back.icon_name().as_deref(), Some("go-previous-symbolic"));
    assert_eq!(back.action_name().as_deref(), Some("win.back"));
    assert!(back
        .tooltip_markup()
        .is_some_and(|tip| tip.contains("Back")));

    shown.tester.send_input(Input::Layout(Layout::Split));
    shown.tester.process_events();
    assert!(toggle.is_visible() && !back.is_visible());
}

#[gtk::test]
fn enter_on_a_row_that_has_the_keyboard_and_is_not_chosen_chooses_it_and_then_opens_it() {
    let shown = open_articles(30);
    shown.outputs();
    let view = shown.tester.model().rows.view().clone();
    view.grab_focus();
    view.scroll_to(4, gtk::ListScrollFlags::FOCUS, None);
    ms(150);
    assert_eq!(shown.selected(), None);

    press(gtk::gdk::Key::Return, gtk::gdk::ModifierType::empty());
    ms(100);

    let outputs = shown.outputs();
    assert!(
        matches!(
            outputs.as_slice(),
            [Output::Selected(Some(open)), Output::Activated(ItemId(26))] if open.id == ItemId(26)
        ),
        "{outputs:?}"
    );
    assert_eq!(selected_title(&shown).as_deref(), Some("Article 26"));
}

// --- The header, and the other things the pane does ----------------------------------

fn subtitle(shown: &Shown) -> String {
    crate::testing::widget_inspection::find_descendant_by_type::<adw::WindowTitle>(&shown.window)
        .expect("the title")
        .subtitle()
        .to_string()
}

#[gtk::test]
fn the_title_has_the_count_of_the_section_in_the_singular_and_in_the_plural_and_zero_when_emptied()
{
    let many = open_articles(5);
    wait_until("the count", || subtitle(&many) == "5 articles");
    drop(many);

    let one = open_articles(1);
    wait_until("the count", || subtitle(&one) == "1 article");
    drop(one);

    let none = open(Fixture::with_articles(2), View::Archive);
    none.wait_for_empty();
    wait_until("the count", || subtitle(&none) == "0 articles");

    // A library with nothing in it yet names the area instead.
    let first_run = open(Fixture::new(), INBOX);
    first_run.wait_for_empty();
    wait_until("the area", || subtitle(&first_run) == "To Read");
}

#[gtk::test]
fn the_count_follows_the_core_but_is_not_asked_more_than_once_a_second() {
    let shown = open_articles(5);
    wait_until("the count", || subtitle(&shown) == "5 articles");
    let asked = shown.script.on.sidebar.times();

    for _ in 0..20 {
        shown.changed(&[1]);
    }
    shown.tester.process_events();

    assert!(
        shown.script.on.sidebar.times() <= asked + 1,
        "twenty events, at most one question at once: {} after {asked}",
        shown.script.on.sidebar.times()
    );
}

#[gtk::test]
fn the_narrow_arrangement_draws_no_selection_and_the_wide_one_does() {
    let shown = open_articles(3);
    let view = shown.tester.model().rows.view().clone();
    assert!(!view.has_css_class("list-narrow"));

    shown.tester.send_input(Input::Layout(Layout::Pages));
    shown.tester.process_events();
    assert!(view.has_css_class("list-narrow"));

    shown.tester.send_input(Input::Layout(Layout::Split));
    shown.tester.process_events();
    assert!(!view.has_css_class("list-narrow"));
}

#[gtk::test]
fn a_row_dragged_offers_the_id_of_its_article_for_a_folder_to_take() {
    let shown = open_articles(3);
    let row = shown.row("Article 2");

    let source = row
        .observe_controllers()
        .into_iter()
        .flatten()
        .find_map(|controller| controller.downcast::<gtk::DragSource>().ok())
        .expect("a drag source on the row");
    let provider = source
        .emit_by_name::<Option<gtk::gdk::ContentProvider>>("prepare", &[&0.0_f64, &0.0_f64])
        .expect("something to drag");

    let value = provider
        .value(gtk::glib::Type::I64)
        .expect("an i64")
        .get::<i64>()
        .expect("an i64");
    assert_eq!(value, 2);
}

// --- Thumbnails -----------------------------------------------------------------

/// A small PNG in a folder of the test, as the cache of images would hold it.
fn png() -> CachedImage {
    png_of([200, 200, 200])
}

/// A picture of one color, brighter towards the top, for the pictures.
fn png_of(color: [u8; 3]) -> CachedImage {
    let mut pixels = Vec::with_capacity(40 * 20 * 4);
    for line in 0..20_u8 {
        for _ in 0..40 {
            let shade = |channel: u8| channel.saturating_sub(line * 4);
            pixels.extend([shade(color[0]), shade(color[1]), shade(color[2]), 255]);
        }
    }
    let bytes = gtk::glib::Bytes::from_owned(pixels);
    let texture =
        gtk::gdk::MemoryTexture::new(40, 20, gtk::gdk::MemoryFormat::R8g8b8a8, &bytes, 40 * 4);
    let path = crate::testing::folder().join(format!(
        "list-thumb-{}.png",
        format_args!("{:02x}{:02x}{:02x}", color[0], color[1], color[2])
    ));
    texture.save_to_png(&path).expect("a file");
    CachedImage {
        path,
        media_type: "image/png",
    }
}

fn with_image(shown: &Shown, id: i64) {
    shown.change_world(|world| {
        world
            .iter_mut()
            .find(|row| row.item.id == ItemId(id))
            .expect("a row")
            .item
            .image_url = Some("https://example.org/picture.png".to_owned());
    });
    shown.changed(&[id]);
}

fn picture_of(row: &gtk::Widget) -> gtk::Picture {
    crate::testing::widget_inspection::find_descendant_by_type::<gtk::Picture>(row)
        .expect("a picture")
}

fn thumb_visible(row: &gtk::Widget) -> bool {
    visible(row, "list-thumb")
}

#[gtk::test]
fn a_thumbnail_keeps_its_room_while_it_is_on_its_way_and_comes_without_stopping_the_screen() {
    let shown = open_articles(3);
    let gate = shown.script.on.image.hold();
    with_image(&shown, 2);

    wait_until("the question", || gate.waiting() == 1);
    let row = shown.row("Article 2");
    assert!(thumb_visible(&row), "the room is kept, so the title stays");
    assert!(picture_of(&row).paintable().is_none());
    // The screen goes on while the core thinks.
    shown.tester.model().rows.select(0, false);
    assert!(matches!(
        shown.outputs().as_slice(),
        [Output::Selected(Some(_))]
    ));

    gate.answer(Some(png()));

    wait_until("the picture", || picture_of(&row).paintable().is_some());
    let paintable = picture_of(&row).paintable().expect("a texture");
    assert_eq!(
        (paintable.intrinsic_width(), paintable.intrinsic_height()),
        (20, 20)
    );
}

#[gtk::test]
fn a_thumbnail_is_the_same_square_beside_a_large_text() {
    crate::testing::display::start_application();
    let settings = gtk::Settings::default().expect("the settings");
    settings.set_gtk_xft_dpi(96 * 1024 * 3 / 2);
    let shown = open_articles(3);
    // Larger than the square, as a picture of a site is.
    let pixels = gtk::glib::Bytes::from_owned(vec![200_u8; 200 * 200 * 4]);
    let format = gtk::gdk::MemoryFormat::R8g8b8a8;
    let path = crate::testing::folder().join("list-thumb-large.png");
    gtk::gdk::MemoryTexture::new(200, 200, format, &pixels, 200 * 4)
        .save_to_png(&path)
        .expect("a file");
    shown.script.on.image.answer_with(move |_| {
        Ok(Some(CachedImage {
            path: path.clone(),
            media_type: "image/png",
        }))
    });
    shown.change_world(|world| {
        world
            .iter_mut()
            .find(|row| row.item.id == ItemId(2))
            .expect("a row")
            .item
            .title = Some("A title with enough words for two whole lines of a row, ".repeat(3));
    });
    with_image(&shown, 2);

    let thumb = || {
        find_all_descendants_by_css_class(shown.tester.widget(), "list-thumb")
            .into_iter()
            .find(|thumb| thumb.is_mapped() && picture_of(thumb).paintable().is_some())
    };
    wait_until("the picture", || {
        thumb().is_some_and(|thumb| thumb.width() > 0)
    });
    let thumb = thumb().expect("the thumbnail");
    let beside = thumb.prev_sibling().expect("the text");
    assert!(beside.height() > 66, "the text is the taller of the two");
    assert_eq!((thumb.width(), thumb.height()), (64, 64));
    // Nor does it ask for more where the row has room to give.
    let (_, natural, _, _) = thumb.measure(gtk::Orientation::Horizontal, beside.height());
    assert_eq!(natural, 64);
    settings.set_gtk_xft_dpi(96 * 1024);
}

#[gtk::test]
fn a_thumbnail_that_nobody_waits_for_any_more_is_given_up() {
    let shown = open_articles(3);
    let gate = shown.script.on.image.hold();
    with_image(&shown, 2);
    wait_until("the question", || gate.waiting() == 1);

    shown.change_world(|world| world.retain(|row| row.item.id != ItemId(2)));
    shown.removed(&[2]);

    wait_until("the question to be given up", || gate.dropped() == 1);
}

/// The height of the row of `title`, as the view gave it.
fn height_of(shown: &Shown, title: &str) -> i32 {
    shown.row(title).parent().expect("an item").height()
}

fn room_is_empty(row: &gtk::Widget) -> bool {
    find_all_descendants_by_css_class(row, "list-thumb")
        .iter()
        .any(|thumb| thumb.has_css_class("list-thumb-missing"))
}

#[gtk::test]
fn an_article_whose_image_is_not_in_the_cache_keeps_its_room_while_it_is_read_and_has_none_when_made_again(
) {
    let shown = open_articles(3);
    let gate = shown.script.on.image.hold();
    with_image(&shown, 2);
    wait_until("the question", || gate.waiting() == 1);
    ms(150);
    let height = height_of(&shown, "Article 2");
    assert!(height > 100, "with the room of the picture: {height}");

    gate.answer(None);

    wait_until("the answer", || room_is_empty(&shown.row("Article 2")));
    crate::testing::display::run_for(std::time::Duration::from_millis(100));
    assert_eq!(
        height_of(&shown, "Article 2"),
        height,
        "a row does not get shorter under the eyes"
    );
    assert!(thumb_visible(&shown.row("Article 2")));
    assert!(
        !thumb_visible(&shown.row("Article 3")),
        "the others never had one"
    );

    // Another article with the same address: the cache knows already, and the
    // row is made with no room.
    shown.change_world(|world| {
        world
            .iter_mut()
            .find(|row| row.item.id == ItemId(3))
            .expect("a row")
            .item
            .image_url = Some("https://example.org/picture.png".to_owned());
    });
    shown.changed(&[3]);
    wait_until("a row with no room", || {
        shown.script.on.image.times() == 1 && !thumb_visible(&shown.row("Article 3"))
    });
}

#[gtk::test]
fn an_image_that_came_after_the_row_was_drawn_is_asked_for_again() {
    let shown = open_articles(3);
    shown.script.on.image.answer(None);
    with_image(&shown, 2);
    wait_until("the answer", || {
        shown.script.on.image.times() == 1 && room_is_empty(&shown.row("Article 2"))
    });

    shown.script.on.image.answer(Some(png()));
    shown.say(Event::Downloaded {
        item: ItemId(2),
        came: Came::Images,
    });

    wait_until("the picture", || {
        picture_of(&shown.row("Article 2")).paintable().is_some()
    });
    assert!(!room_is_empty(&shown.row("Article 2")));
}

// --- A row is not markup -------------------------------------------------------------

#[gtk::test]
fn titles_and_names_with_markup_characters_are_shown_as_they_are() {
    let shown = open(Fixture::with_library(), INBOX);
    shown.wait_for_titles(&[
        sample::DOCUMENT,
        sample::NO_TEXT_TO_SHOW,
        sample::FAVORITE_ON_THE_WAY,
        sample::PLAIN,
    ]);
    let row = shown.row(sample::PLAIN);
    assert_eq!(
        text(&row, "list-author").as_deref(),
        Some("Ana Souza & Sons")
    );
    for label in find_all_descendants_by_css_class(&row, "list-title") {
        let label = label.downcast::<gtk::Label>().expect("a label");
        assert!(!label.uses_markup(), "a title comes from outside");
    }
}

// --- The pointer, the focus and the scroll ----------------------------------------

fn ms(millis: u64) {
    crate::testing::display::run_for(std::time::Duration::from_millis(millis));
}

/// An event of a real pointer on the Broadway display, through the fake
/// browser (`build-aux/broadway-client.py`): `m x y` moves, `p` presses, `r`
/// releases. It comes back when the window has heard the last of the events, and
/// not after a time: on a busy machine the fake browser is late.
fn pointer(shown: &Shown, line: &str) {
    use std::io::Write;
    let last = if line.lines().last().is_some_and(|at| at.starts_with('r')) {
        gtk::gdk::EventType::ButtonRelease
    } else {
        gtk::gdk::EventType::MotionNotify
    };
    let heard = std::rc::Rc::new(std::cell::Cell::new(false));
    let ear = gtk::EventControllerLegacy::new();
    ear.set_propagation_phase(gtk::PropagationPhase::Capture);
    ear.connect_event({
        let heard = std::rc::Rc::clone(&heard);
        move |_, event| {
            if event.event_type() == last {
                heard.set(true);
            }
            gtk::glib::Propagation::Proceed
        }
    });
    shown.window.add_controller(ear.clone());
    let path = std::env::var_os("LECTERN_KEYS_FILE").expect("run the test with `make test`");
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(path)
        .expect("the file of the fake browser");
    writeln!(file, "{line}").expect("a line");
    wait_until("the window to hear the pointer", || heard.get());
    shown.window.remove_controller(&ear);
    ms(50);
}

/// The middle of the row of `title`, in the coordinates of the display.
fn middle_of(shown: &Shown, title: &str) -> (i32, i32) {
    let bounds = shown
        .row(title)
        .compute_bounds(&shown.window)
        .expect("a place");
    let (dx, dy) = shown.window.surface_transform();
    #[expect(clippy::cast_possible_truncation, reason = "pixels of a window")]
    (
        (f64::from(bounds.x()) + f64::from(bounds.width()) / 2.0 + dx) as i32,
        (f64::from(bounds.y()) + f64::from(bounds.height()) / 2.0 + dy) as i32,
    )
}

/// Scrolls to the bottom, a screen after the other, until `enough` says so.
/// It stops the test, saying where the list was, after 30 seconds: a test that
/// waits for a state waits for a time as well, never forever.
fn scroll_down_until(shown: &Shown, what: &str, enough: impl Fn(&Shown) -> bool) -> u32 {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let adjustment = shown.tester.model().rows.scroll.vadjustment();
    let mut steps = 0;
    while !enough(shown) {
        assert!(
            std::time::Instant::now() < end,
            "gave up waiting for {what}: {} rows held after {steps} steps, scroll {}/{}, stopped {}",
            shown.held(),
            adjustment.value(),
            adjustment.upper(),
            shown.tester.model().stopped
        );
        let value = adjustment.value() + adjustment.page_size();
        adjustment.set_value(value.min(adjustment.upper()));
        ms(5);
        steps += 1;
    }
    steps
}

/// A list of `count` articles with `pages` pages of it held.
fn held_pages(count: i64, pages: usize) -> Shown {
    let shown = open_articles(count);
    scroll_down_until(&shown, "the pages", |shown| shown.held() >= pages * 50);
    ms(100);
    shown
}

/// The keyboard in the list, on row `at` and the one after it.
fn keyboard_at(shown: &Shown, at: u32) {
    let none = gtk::gdk::ModifierType::empty();
    let view = shown.tester.model().rows.view().clone();
    view.grab_focus();
    ms(100);
    view.scroll_to(
        at,
        gtk::ListScrollFlags::FOCUS | gtk::ListScrollFlags::SELECT,
        None,
    );
    ms(200);
    press(gtk::gdk::Key::Down, none);
    press(gtk::gdk::Key::Down, none);
    shown.outputs();
}

#[gtk::test]
fn a_pointer_over_the_rows_chooses_nothing_and_the_wheel_under_a_still_pointer_neither() {
    let shown = open_articles(120);
    shown.outputs();

    for title in ["Article 119", "Article 118", "Article 116"] {
        let (x, y) = middle_of(&shown, title);
        pointer(&shown, &format!("m {x} {y}"));
    }
    let adjustment = shown.tester.model().rows.scroll.vadjustment();
    for _ in 0..3 {
        adjustment.set_value(adjustment.value() + 300.0);
        ms(150);
    }

    assert_eq!(shown.selected(), None);
    assert!(shown.outputs().is_empty(), "nobody clicked");
}

#[gtk::test]
fn a_click_chooses_the_row_under_the_pointer_and_opens_it_once() {
    let shown = open_articles(120);
    shown.outputs();
    let (x, y) = middle_of(&shown, "Article 118");

    pointer(&shown, &format!("m {x} {y}"));
    // Pressed and released in one go: the fake browser does not answer the
    // grab that GTK asks for on a press, and a press that waits is cancelled.
    pointer(&shown, &format!("p {x} {y}\nr {x} {y}"));

    assert_eq!(selected_title(&shown).as_deref(), Some("Article 118"));
    let outputs = shown.outputs();
    assert!(
        matches!(
            outputs.as_slice(),
            [Output::Selected(Some(open)), Output::Activated(ItemId(118))] if open.id == ItemId(118)
        ),
        "{outputs:?}"
    );
}

#[gtk::test]
fn archiving_the_chosen_article_far_down_the_list_keeps_the_place_and_tells_the_next_one_only() {
    let shown = held_pages(1_000, 12);
    keyboard_at(&shown, 300);
    let adjustment = shown.tester.model().rows.scroll.vadjustment();
    let chosen = shown.selected().expect("a row chosen");
    let place = adjustment.value();
    assert!(place > 20_000.0, "far down: {place}");

    shown.tester.send_input(Input::Left(chosen));
    shown.change_world(|world| {
        world
            .iter_mut()
            .find(|row| row.item.id == chosen)
            .expect("a row")
            .item
            .archived = true;
    });
    shown.changed(&[chosen.0]);
    ms(250);

    assert!(
        (adjustment.value() - place).abs() < 300.0,
        "the person was thrown from {place} to {}",
        adjustment.value()
    );
    assert_eq!(shown.selected(), Some(ItemId(chosen.0 - 1)));
    let outputs = shown.outputs();
    assert!(
        matches!(outputs.as_slice(), [Output::Selected(Some(open))] if open.id == ItemId(chosen.0 - 1)),
        "{outputs:?}"
    );
    // The keyboard is where the person was: Down goes on from there.
    press(gtk::gdk::Key::Down, gtk::gdk::ModifierType::empty());
    ms(150);
    assert_eq!(shown.selected(), Some(ItemId(chosen.0 - 2)));
}

#[gtk::test]
fn the_chosen_article_that_a_sync_takes_far_from_the_view_does_not_move_the_view() {
    let shown = held_pages(1_000, 12);
    keyboard_at(&shown, 3);
    let adjustment = shown.tester.model().rows.scroll.vadjustment();
    adjustment.set_value(43_200.0);
    ms(200);
    let chosen = shown.selected().expect("a row chosen");
    let place = adjustment.value();

    shown.change_world(|world| world.retain(|row| row.item.id != chosen));
    shown.removed(&[chosen.0]);
    ms(250);

    assert!(
        (adjustment.value() - place).abs() < 150.0,
        "the view went from {place} to {}",
        adjustment.value()
    );
    let outputs = shown.outputs();
    assert!(
        matches!(outputs.as_slice(), [Output::Selected(Some(_))]),
        "{outputs:?}"
    );
}

#[gtk::test]
fn an_article_saved_again_while_the_keyboard_is_on_it_keeps_the_place_of_the_person() {
    let shown = held_pages(1_000, 12);
    keyboard_at(&shown, 300);
    let adjustment = shown.tester.model().rows.scroll.vadjustment();
    let chosen = shown.selected().expect("a row chosen").0;
    let place = adjustment.value();

    shown.change_world(|world| {
        let at = world
            .iter()
            .position(|row| row.item.id.0 == chosen)
            .expect("a row");
        let mut row = world.remove(at);
        row.item.saved_at = jiff::Timestamp::from_second(30_000).expect("a time");
        let at = world.partition_point(|other| other.position() < row.position());
        world.insert(at, row);
    });
    shown.changed(&[chosen]);
    ms(250);

    assert!(
        (adjustment.value() - place).abs() < 300.0,
        "from {place} to {}",
        adjustment.value()
    );
    assert_eq!(shown.selected(), Some(ItemId(chosen)), "still the same");
    assert!(shown.outputs().is_empty(), "nothing new to tell");
}

// --- A page that fails -----------------------------------------------------------

#[gtk::test]
fn end_with_pages_that_fail_asks_once_and_says_it_once_and_try_again_goes_on() {
    let shown = open_articles(400);
    let before = shown.script.on.list.times();
    shown
        .script
        .on
        .list
        .answer_with(|_| Err(FacadeError::Offline));

    shown.tester.send_input(Input::End);
    ms(1_000);

    assert_eq!(shown.script.on.list.times() - before, 1, "one question");
    assert_eq!(shown.notices.all().len(), 1, "one notice");
    assert!(shown.tester.model().banner.is_revealed());

    // Scrolling does not ask for what failed, however much.
    let adjustment = shown.tester.model().rows.scroll.vadjustment();
    for _ in 0..20 {
        adjustment.set_value(adjustment.upper());
        ms(10);
        adjustment.set_value(adjustment.upper() - 900.0);
        ms(10);
    }
    assert_eq!(shown.script.on.list.times() - before, 1);
    assert_eq!(shown.notices.all().len(), 1);

    // The network is back, and still nothing happens by itself.
    shown.script.on.list.unscript();
    adjustment.set_value(adjustment.upper());
    ms(300);
    assert_eq!(shown.held(), 50);

    shown.tester.send_input(Input::Retry);
    wait_until("the line to go", || {
        !shown.tester.model().banner.is_revealed()
    });
    adjustment.set_value(adjustment.upper());
    wait_until("the second page", || shown.held() == 100);
}

#[gtk::test]
fn a_page_that_comes_after_a_failure_takes_the_line_away() {
    let shown = open_articles(400);
    shown
        .script
        .on
        .list
        .answer_with(|_| Err(FacadeError::Offline));
    let adjustment = shown.tester.model().rows.scroll.vadjustment();
    adjustment.set_value(adjustment.upper());
    wait_until("the line", || shown.tester.model().banner.is_revealed());
    shown.script.on.list.unscript();

    // The person asks for the end: that is a word, and it goes through.
    shown.tester.send_input(Input::End);

    wait_until("the line to go", || {
        !shown.tester.model().banner.is_revealed()
    });
    wait_until("the last article", || shown.selected() == Some(ItemId(1)));
}

// --- The keys -------------------------------------------------------------------

#[gtk::test]
fn j_takes_the_keyboard_with_the_selection_so_the_arrows_and_enter_go_on_from_there() {
    let shown = open_articles(60);
    shown.outputs();
    keyboard_on_the_main_menu(&shown);
    for _ in 0..4 {
        shown.tester.send_input(Input::Action(Id::NextItem));
        shown.tester.process_events();
    }
    ms(150);
    assert_eq!(selected_title(&shown).as_deref(), Some("Article 57"));
    assert_eq!(
        row_with_the_keyboard(&shown).as_deref(),
        Some("Article 57"),
        "the keyboard went with the selection"
    );
    shown.outputs();

    press(gtk::gdk::Key::Down, gtk::gdk::ModifierType::empty());
    ms(100);
    assert_eq!(selected_title(&shown).as_deref(), Some("Article 56"));
    shown.outputs();

    press(gtk::gdk::Key::Return, gtk::gdk::ModifierType::empty());
    let outputs = shown.outputs();
    assert!(
        matches!(outputs.as_slice(), [Output::Activated(ItemId(56))]),
        "Enter opens the one that is chosen: {outputs:?}"
    );
}

#[gtk::test]
fn j_in_the_article_goes_to_the_next_one_and_leaves_the_keyboard_in_the_page() {
    let shown = open_articles(60);
    // The panes side by side: the list, and what stands for the page.
    let page = gtk::Button::with_label("the page");
    let panes = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    shown.window.set_child(None::<&gtk::Widget>);
    panes.append(shown.tester.widget());
    panes.append(&page);
    shown.window.set_child(Some(&panes));
    ms(150);
    shown.tester.model().rows.select(3, true);
    assert!(page.grab_focus());

    shown.tester.send_input(Input::Action(Id::NextItem));

    wait_until("the next", || {
        selected_title(&shown).as_deref() == Some("Article 56")
    });
    ms(100);
    assert!(page.has_focus(), "Space goes on scrolling the article");
}

#[gtk::test]
fn end_and_then_home_do_not_end_at_the_last_article_when_the_pages_come() {
    let shown = open_articles(400);
    shown.tester.model().rows.view().grab_focus();
    press(gtk::gdk::Key::Home, gtk::gdk::ModifierType::empty());
    assert_eq!(selected_title(&shown).as_deref(), Some("Article 400"));
    let gate = shown.script.on.list.hold();

    press(gtk::gdk::Key::End, gtk::gdk::ModifierType::empty());
    wait_until("the page", || gate.waiting() == 1);
    press(gtk::gdk::Key::Home, gtk::gdk::ModifierType::empty());
    shown.script.on.list.unscript();
    let (rows, next) = {
        let world = shown.script.world.lock().expect("a lock");
        (world[50..100].to_vec(), Some(world[99].position().cursor()))
    };
    gate.answer(Page { rows, next });
    wait_until("the page", || shown.held() == 100);
    ms(500);

    assert_eq!(shown.held(), 100, "no more pages for what nobody wants");
    assert_eq!(selected_title(&shown).as_deref(), Some("Article 400"));
}

// --- What a screen reader hears --------------------------------------------------

#[gtk::test]
fn a_row_has_a_name_and_a_description_for_the_screen_reader_in_the_item_that_gets_the_focus() {
    let shown = open(Fixture::with_library(), INBOX);
    shown.wait_for_titles(&[
        sample::DOCUMENT,
        sample::NO_TEXT_TO_SHOW,
        sample::FAVORITE_ON_THE_WAY,
        sample::PLAIN,
    ]);
    // The row of the favorite: its source, author, time left, mark and tags.
    let (name, description) = shown
        .tester
        .model()
        .rows
        .accessible_of(2)
        .expect("a row on screen");

    assert_eq!(name, sample::FAVORITE_ON_THE_WAY);
    assert!(
        description.starts_with(
            "markup.example.org, Bruno <bruno@example.org>, 2 min left, Favorite, essays, web, "
        ),
        "{description}"
    );
}

// --- The day ---------------------------------------------------------------------

#[gtk::test]
fn the_dates_are_looked_at_again_when_the_window_becomes_the_one_in_use() {
    const AT: i64 = 1_797_681_600;
    let shown = open_articles(3);
    NOW.with(|now| now.set(AT));
    shown.change_world(|world| {
        for row in world.iter_mut() {
            row.item.saved_at = jiff::Timestamp::from_second(AT - 3_600).expect("a time");
        }
    });
    shown.say(Event::Reload);
    let dates = |shown: &Shown| -> Vec<String> {
        shown
            .on_screen()
            .iter()
            .filter_map(|row| text(row, "list-date"))
            .collect()
    };
    wait_until("today", || dates(&shown) == ["Today"; 3]);
    wait_until("the window in use", || shown.window.is_active());

    // The machine slept through midnight: nothing told the list.
    NOW.with(|now| now.set(AT + 86_400));
    shown.window.notify("is-active");

    wait_until("yesterday", || dates(&shown) == ["Yesterday"; 3]);
}

// --- What comes late ---------------------------------------------------------------

#[gtk::test]
fn the_old_answer_about_an_article_asked_for_from_outside_is_not_taken_for_the_new_one() {
    let shown = open_articles(220);
    // The first article asked for is in the Archive: it does not belong here.
    shown.change_world(|world| {
        world
            .iter_mut()
            .find(|row| row.item.id == ItemId(5))
            .expect("a row")
            .item
            .archived = true;
    });
    let row_of = |id: i64| {
        shown
            .script
            .world
            .lock()
            .expect("a lock")
            .iter()
            .find(|row| row.item.id == ItemId(id))
            .expect("a row")
            .clone()
    };
    let gate = shown.script.on.item.hold();
    shown.tester.send_input(Input::Select(ItemId(5)));
    shown.tester.send_input(Input::Select(ItemId(10)));
    wait_until("both questions", || gate.waiting() == 2);

    gate.answer(row_of(5));
    gate.answer(row_of(10));

    wait_until("the second one", || shown.selected() == Some(ItemId(10)));
}

#[gtk::test]
fn a_favorite_that_was_archived_and_is_saved_again_says_the_reader_its_new_buttons() {
    let shown = open(Fixture::with_library(), View::Liked);
    wait_until("the rows", || shown.held() > 0);
    let at = shown
        .tester
        .model()
        .listing
        .held()
        .rows()
        .iter()
        .position(|row| row.item.archived)
        .expect("an archived favorite");
    let id = shown.tester.model().listing.held().rows()[at].item.id;
    shown.tester.model().rows.select(at, false);
    shown.outputs();

    shown.change_world(|world| {
        let at = world
            .iter()
            .position(|row| row.item.id == id)
            .expect("a row");
        let mut row = world.remove(at);
        row.item.archived = false;
        row.item.saved_at = jiff::Timestamp::from_second(4_000_000_000).expect("a time");
        let at = world.partition_point(|other| other.position() < row.position());
        world.insert(at, row);
    });
    shown.changed(&[id.0]);

    wait_until("the news", || {
        let outputs = shown.outputs();
        matches!(
            outputs.as_slice(),
            [Output::Updated(open)] if open.id == id && !open.archived && open.liked
        )
    });
}

fn a_tag(id: i64, name: &str, items: u32) -> lectern_core::library::tags::TagCount {
    lectern_core::library::tags::TagCount {
        tag: lectern_core::library::types::Tag {
            id: TagId(id),
            remote_id: None,
            name: name.to_owned(),
        },
        items,
    }
}

#[gtk::test]
fn the_count_of_a_tag_that_comes_late_is_not_shown_for_the_next_one() {
    let shown = open(Fixture::with_library(), INBOX);
    wait_until("the rows", || shown.held() > 0);
    let gate = shown.script.on.sidebar.hold();
    let first = gate.waiting();
    shown.tester.send_input(Input::Show {
        view: View::Tag(TagId(11)),
        name: "first".to_owned(),
    });
    wait_until("the question", || gate.waiting() > first);
    shown.tester.send_input(Input::Show {
        view: View::Tag(TagId(12)),
        name: "second".to_owned(),
    });
    shown.tester.process_events();
    let sidebar = |open_tag| lectern_core::facade::row::Sidebar {
        inbox: 4,
        favorites: 2,
        archive: 3,
        folders: Vec::new(),
        tags: Vec::new(),
        tags_total: 0,
        open_tag: Some(open_tag),
    };

    // The answer for the first tag, as the second one is on screen.
    gate.answer(sidebar(a_tag(11, "first", 7)));
    ms(300);

    assert_eq!(subtitle(&shown), "", "seven articles are of another tag");
}

// --- The line of the source ---------------------------------------------------------

#[gtk::test]
fn the_source_takes_at_most_sixty_percent_of_the_line_and_the_author_gives_way_first() {
    let shown = open_articles(3);
    shown.change_world(|world| {
        let cases = [
            (
                "a-very-long-newsletter.pragmaticengineer.example.org",
                "Gergely Orosz",
            ),
            ("a.example", "Ana Maria Machado de Assis Junior Neto and the other seven authors of the long essay"),
        ];
        for (row, (site, author)) in world.iter_mut().zip(cases) {
            row.item.domain = Some(site.to_owned());
            row.item.author = Some(author.to_owned());
        }
    });
    shown.say(Event::Reload);
    wait_until("the sources", || {
        shown.on_screen().iter().any(|row| {
            text(row, "list-source").as_deref()
                == Some("a-very-long-newsletter.pragmaticengineer.example.org")
        })
    });
    let label_of = |row: &gtk::Widget, class: &str| {
        find_all_descendants_by_css_class(row, class)
            .pop()
            .and_then(|widget| widget.downcast::<gtk::Label>().ok())
            .expect("a label")
    };

    for width in [320, 358, 386] {
        crate::testing::display::resize(&shown.window, width, 700);
        ms(200);
        // The long source, the short author.
        let row = shown.row("Article 3");
        let (source, author) = (label_of(&row, "list-source"), label_of(&row, "list-author"));
        let line = find_all_descendants_by_css_class(&row, "list-meta")[0].width();
        assert!(
            f64::from(source.width()) <= f64::from(line) * 0.6 + 1.0,
            "{width}: the source takes {} of {line}",
            source.width()
        );
        assert!(source.layout().is_ellipsized(), "{width}");
        assert!(author.is_child_visible() && author.width() > 0, "{width}");

        // The short source, the long author: the author is cut, not the source.
        let row = shown.row("Article 2");
        let (source, author) = (label_of(&row, "list-source"), label_of(&row, "list-author"));
        assert!(!source.layout().is_ellipsized(), "{width}");
        assert!(author.layout().is_ellipsized(), "{width}");
    }
}

// --- Twenty thousand articles ---------------------------------------------------

/// Watches the GTK thread: the longest time the loop went without running a
/// timer that asks to run every 2 ms is the longest time something held it.
struct Stalls {
    worst: std::rc::Rc<Cell<std::time::Duration>>,
    source: Option<gtk::glib::SourceId>,
}

impl Stalls {
    fn watch() -> Self {
        let last = std::rc::Rc::new(Cell::new(std::time::Instant::now()));
        let worst = std::rc::Rc::new(Cell::new(std::time::Duration::ZERO));
        let source = gtk::glib::timeout_add_local(std::time::Duration::from_millis(2), {
            let (last, worst) = (last.clone(), worst.clone());
            move || {
                let gap = last.get().elapsed();
                worst.set(worst.get().max(gap));
                last.set(std::time::Instant::now());
                gtk::glib::ControlFlow::Continue
            }
        });
        Self {
            worst,
            source: Some(source),
        }
    }

    /// The longest stall since the last call.
    fn worst(&self) -> std::time::Duration {
        self.worst.replace(std::time::Duration::ZERO)
    }
}

impl Drop for Stalls {
    fn drop(&mut self) {
        if let Some(source) = self.source.take() {
            source.remove();
        }
    }
}

/// How long the screen may hold the GTK thread in one go, in these tests:
/// about twenty-five frames. What is measured is a tenth of it, in a debug build
/// on a shared machine (see `plans/TAR-067.md`); the room is for the machine.
const LONGEST_STALL: std::time::Duration = std::time::Duration::from_millis(400);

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
fn a_library_of_twenty_thousand_opens_scrolls_and_reloads_without_holding_the_screen() {
    use std::time::Instant;

    let fixture = Fixture::with_articles(20_000);

    // Opening: from the launch of the list, with its window, to the first rows
    // on screen. The watch begins after the application started: its timer
    // leaves the loop never quiet, which is what `settle` waits for.
    start_application();
    Look::Light.apply();
    let stalls = Stalls::watch();
    let shown = open_started(fixture, INBOX);
    let started = shown.born;
    wait_until("the first rows", || !shown.titles().is_empty());
    let opened = started.elapsed();
    let open_stall = stalls.worst();
    assert_eq!(shown.titles()[0], "Article 20000");
    assert_eq!(shown.held(), 50, "a page, not twenty thousand");

    // Scrolling: down through the first 3,000 rows, by the height of a screen
    // at a time, the pages coming as they are needed.
    let started = Instant::now();
    // The stall of each step is kept: the longest one is the number.
    let scroll_stall = Cell::new(std::time::Duration::ZERO);
    let steps = scroll_down_until(&shown, "3,000 rows", |shown| {
        scroll_stall.set(scroll_stall.get().max(stalls.worst()));
        shown.held() >= 3_000
    });
    let scroll_stall = scroll_stall.get();
    let scrolled = started.elapsed();

    // Choosing the last article: every page comes. End is what it asks.
    let started = Instant::now();
    shown.tester.send_input(Input::End);
    crate::testing::display::wait_while_it_works("the last article", || {
        shown.selected() == Some(ItemId(1)) && shown.held() == 20_000
    });
    let to_the_end = started.elapsed();
    let end_stall = stalls.worst();

    // A reload with everything held: the core is asked for 20,000 rows and
    // nothing changed, so nothing is touched.
    // Twenty thousand rows are work for the processor, and a slow machine that
    // runs other tests gives it its time late: it is waited for while it works.
    crate::testing::display::wait_while_it_works("the end on screen", || {
        shown
            .titles()
            .last()
            .is_some_and(|title| title == "Article 1")
    });
    let before = shown.titles();
    let changes = Rc::new(Cell::new(0_u32));
    let model = shown.tester.model().rows.view().model().expect("a model");
    model.connect_items_changed({
        let changes = Rc::clone(&changes);
        move |_, _, _, _| changes.set(changes.get() + 1)
    });
    let started = Instant::now();
    shown.say(Event::Reload);
    crate::testing::display::wait_while_it_works("the reload", || {
        !shown.tester.model().listing.is_loading()
    });
    shown.tester.process_events();
    let reloaded = started.elapsed();
    let reload_stall = stalls.worst();
    assert_eq!(shown.held(), 20_000);
    assert_eq!(shown.titles(), before);
    assert_eq!(changes.get(), 0, "the store was not touched");

    eprintln!(
        "TAR-067 measures: open {opened:?} (longest stall {open_stall:?}); \
         scroll to row 3000 in {steps} steps {scrolled:?} (longest stall {scroll_stall:?}); \
         End, 20,000 rows, {to_the_end:?} (longest stall {end_stall:?}); \
         reload of 20,000 {reloaded:?} (longest stall {reload_stall:?})"
    );
    // A stall is the machine's as much as the list's: on a machine that other
    // builds and tests are using (the load is over half a core per core) the
    // numbers are printed above and not held against the list.
    if machine_is_busy() {
        eprintln!("TAR-067: the machine is busy, the stalls are not asserted");
        return;
    }
    for (what, stall) in [
        ("opening", open_stall),
        ("scrolling", scroll_stall),
        ("going to the end", end_stall),
        ("reloading", reload_stall),
    ] {
        assert!(
            stall < LONGEST_STALL,
            "{what} held the screen for {stall:?}"
        );
    }
}

// --- The pictures ---------------------------------------------------------------

/// The list in the three sizes of the design, light and dark, for each state:
/// written to `_build/pictures/`, to be put beside the approved ones.
#[gtk::test]
fn the_list_in_pictures() {
    use crate::testing::picture::{self, Shot, SHOTS};
    // A Saturday, noon in UTC: today, yesterday, this year and another one.
    const NOW_AT: i64 = 1_797_681_600;
    let width = |shot: Shot| match shot.name {
        "wide" => 386,
        "medium" => 358,
        _ => shot.width,
    };
    let photograph_all = |shown: &Shown, name: &str| {
        for shot in SHOTS {
            let narrow = shot.name == "narrow";
            shown.tester.send_input(Input::Layout(if narrow {
                Layout::Pages
            } else {
                Layout::Split
            }));
            for look in [Look::Light, Look::Dark] {
                let sized = Shot {
                    width: width(shot),
                    ..shot
                };
                picture::photograph(&shown.window, sized, look, &format!("list-{name}"));
            }
        }
    };
    let states: [(&str, Fixture, View); 3] = [
        ("inbox", Fixture::with_library(), INBOX),
        ("favorites", Fixture::with_library(), View::Liked),
        ("archive", Fixture::with_library(), View::Archive),
    ];
    for (name, fixture, view) in states {
        let shown = open(fixture, view);
        wait_until("the rows", || !shown.titles().is_empty());
        NOW.with(|now| now.set(NOW_AT));
        let days_ago = [0_i64, 1, 20, 40, 90, 150, 200, 400, 500];
        shown.change_world(|world| {
            for (row, days) in world.iter_mut().zip(days_ago.iter().cycle()) {
                row.item.saved_at =
                    jiff::Timestamp::from_second(NOW_AT - days * 86_400 - 3_600).expect("a time");
            }
        });
        // The pictures come in the colors of the lines (a request per article).
        shown
            .script
            .on
            .image
            .answer_with(|_| Ok(Some(png_of([230, 120, 40]))));
        let ids: Vec<i64> = shown
            .script
            .world
            .lock()
            .expect("a lock")
            .iter()
            .map(|row| row.item.id.0)
            .collect();
        shown.change_world(|world| {
            for row in world.iter_mut().filter(|row| row.item.id.0 % 2 == 1) {
                row.item.image_url = Some("https://example.org/picture.png".to_owned());
            }
        });
        shown.changed(&ids);
        wait_until("the dates", || {
            shown.on_screen().first().is_some_and(|row| {
                text(row, "list-date").is_some_and(|date| date != "Dec 31, 1969")
            })
        });
        crate::testing::display::run_for(std::time::Duration::from_millis(300));
        photograph_all(&shown, name);
    }

    let empties: [(&str, Fixture, View, Option<&str>); 6] = [
        ("empty-first-run", Fixture::new(), INBOX, None),
        (
            "empty-favorites",
            Fixture::with_articles(2),
            View::Liked,
            None,
        ),
        (
            "empty-archive",
            Fixture::with_articles(2),
            View::Archive,
            None,
        ),
        (
            "empty-folder",
            Fixture::with_articles(2),
            View::Folder(FolderId(77)),
            Some("Reading list"),
        ),
        (
            "empty-tag",
            Fixture::with_articles(2),
            View::Tag(TagId(77)),
            Some("rust"),
        ),
        ("empty-caught-up", Fixture::with_library(), INBOX, None),
    ];
    for (name, fixture, view, title) in empties {
        let shown = open(fixture, view);
        // The actions of the window, so that the buttons look as they do there.
        let actions = gtk::gio::SimpleActionGroup::new();
        for name in ["save-article", "connect-instapaper"] {
            actions.add_action(&gtk::gio::SimpleAction::new(name, None));
        }
        shown.window.insert_action_group("win", Some(&actions));
        if let Some(title) = title {
            shown.tester.send_input(Input::Name(title.to_owned()));
        }
        if name == "empty-caught-up" {
            wait_until("the rows", || !shown.titles().is_empty());
            shown.change_world(|world| world.retain(|row| row.item.archived));
            shown.removed(&[9, 7, 2, 1]);
        }
        shown.wait_for_empty();
        photograph_all(&shown, name);
    }
}

#[gtk::test]
fn a_list_with_nothing_to_choose_says_so_once_and_takes_it_back() {
    let shown = open_articles(1);
    let said = |shown: &Shown| {
        shown
            .outputs()
            .into_iter()
            .filter_map(|output| match output {
                Output::Empty(empty) => Some(empty),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert!(said(&shown).is_empty(), "there is one");

    let kept = shown.script.world.lock().expect("a lock").clone();
    shown.change_world(Vec::clear);
    shown.removed(&[1]);
    shown.wait_for_empty();
    assert_eq!(said(&shown), [true]);

    // An article comes back (an Undo, the phone): it is said once more.
    shown.change_world(|world| *world = kept);
    shown.say(Event::Reload);
    let mut again = Vec::new();
    wait_until("the list to take it back", || {
        again.extend(said(&shown));
        !again.is_empty()
    });
    assert_eq!(again, [false]);

    shown.tester.send_input(Input::Area(Area::Books));
    assert_eq!(said(&shown), [true], "nothing to choose there");
    shown.tester.send_input(Input::Area(Area::Documents));
    assert!(said(&shown).is_empty(), "and nothing is said twice");
}

// --- What the person asked for is not undone by older news (TAR-080) ---------

/// The page after the rows that are held, from the world.
fn the_page_after_the_rows_held(shown: &Shown) -> Page {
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
    Page {
        next: rows
            .last()
            .filter(|_| all.len() > 50)
            .map(|row| lectern_core::library::items::Cursor::from(&row.item)),
        rows,
    }
}

/// Article `item` is undone (in the rows, chosen), End is pressed and the pages
/// are on their way; then older news takes the article out.
fn end_pressed_then(news: impl Fn(&Shown), undone: bool) -> Option<String> {
    let shown = open_articles(120);
    if undone {
        shown.tester.send_input(Input::Select(ItemId(118)));
    } else {
        shown.tester.model().rows.choose(2);
    }
    wait_until("the article", || shown.selected() == Some(ItemId(118)));
    crate::testing::display::settle();
    let pages = shown.script.on.list.hold();
    shown.tester.send_input(Input::End);
    wait_until("a page", || pages.waiting() == 1);
    assert!(matches!(shown.tester.model().wanted, Some(Wanted::Last)));
    news(&shown);
    crate::testing::display::settle();
    let held = shown.held();
    pages.open();
    let page = the_page_after_the_rows_held(&shown);
    assert!(pages.answer(page));
    wait_until("the page", || shown.held() > held);
    crate::testing::display::settle();
    selected_title(&shown)
}

#[gtk::test]
fn end_pressed_while_pages_come_is_not_forgotten_by_an_old_left_of_an_undone_article() {
    let end = end_pressed_then(
        |shown| shown.tester.send_input(Input::Left(ItemId(118))),
        true,
    );
    assert_eq!(end.as_deref(), Some("Article 1"));
}

#[gtk::test]
fn end_pressed_while_pages_come_is_not_forgotten_when_the_row_of_an_undone_article_leaves() {
    let end = end_pressed_then(
        |shown| {
            archive_in_the_world(shown, 118, true);
            shown.changed(&[118]);
            wait_until("the row gone", || {
                !shown
                    .tester
                    .model()
                    .listing
                    .held()
                    .rows()
                    .iter()
                    .any(|row| row.item.id == ItemId(118))
            });
        },
        true,
    );
    assert_eq!(end.as_deref(), Some("Article 1"));
}

#[gtk::test]
fn end_pressed_while_pages_come_is_not_forgotten_when_the_chosen_row_leaves_with_no_undo() {
    let end = end_pressed_then(
        |shown| {
            archive_in_the_world(shown, 118, true);
            shown.changed(&[118]);
        },
        false,
    );
    assert_eq!(end.as_deref(), Some("Article 1"));
}

#[gtk::test]
fn j_on_the_last_row_held_is_not_forgotten_by_an_old_left() {
    let shown = open_articles(120);
    let last = shown
        .tester
        .model()
        .listing
        .held()
        .rows()
        .last()
        .expect("a row")
        .item
        .id;
    shown.tester.send_input(Input::Select(last));
    wait_until("the article", || shown.selected() == Some(last));
    crate::testing::display::settle();
    // The page that came near the end may have come: hold from here.
    let last = shown
        .tester
        .model()
        .listing
        .held()
        .rows()
        .last()
        .expect("a row")
        .item
        .id;
    let pages = shown.script.on.list.hold();
    shown.tester.send_input(Input::Select(last));
    wait_until("the article", || shown.selected() == Some(last));
    shown.tester.process_events();
    shown.tester.send_input(Input::Action(Id::NextItem));
    shown.tester.process_events();
    assert!(
        matches!(shown.tester.model().wanted, Some(Wanted::After(_))),
        "{:?} {last:?}",
        shown.tester.model().wanted
    );
    shown.tester.send_input(Input::Left(last));
    crate::testing::display::settle();
    let held = shown.held();
    pages.open();
    let page = the_page_after_the_rows_held(&shown);
    assert!(pages.answer(page));
    wait_until("the page", || shown.held() > held);
    crate::testing::display::settle();
    assert_eq!(shown.selected(), Some(ItemId(last.0 - 1)));
}

/// The first row was undone; old news takes the row out; the person presses Up
/// on the row that the list went to (the first one now), or Enter on it.
fn the_person_acts_on_the_next_row_while(act: impl Fn(&Shown)) -> Option<String> {
    let shown = open_articles(5);
    shown.tester.send_input(Input::Select(ItemId(5)));
    wait_until("the article", || shown.selected() == Some(ItemId(5)));
    crate::testing::display::settle();
    let gate = shown.script.on.item.hold();
    let back = row_in_the_world(&shown, 5);
    archive_in_the_world(&shown, 5, true);
    shown.changed(&[5]);
    wait_until("the next", || {
        shown.selected() == Some(ItemId(4)) && shown.held() == 4
    });
    wait_until("the question", || gate.waiting() == 1);
    act(&shown);
    shown.tester.process_events();
    archive_in_the_world(&shown, 5, false);
    gate.answer(back);
    shown.changed(&[5]);
    wait_until("the row", || shown.held() == 5);
    crate::testing::display::settle();
    selected_title(&shown)
}

#[gtk::test]
fn up_gives_the_undone_article_up_when_the_list_went_to_the_next_row() {
    let now = the_person_acts_on_the_next_row_while(|shown| shown.tester.send_input(Input::GiveUp));
    assert_eq!(now.as_deref(), Some("Article 4"));
}

#[gtk::test]
fn enter_on_the_next_row_gives_the_undone_article_up() {
    let now =
        the_person_acts_on_the_next_row_while(|shown| shown.tester.send_input(Input::Activate(0)));
    assert_eq!(now.as_deref(), Some("Article 4"));
}

/// The same after `Left`, whose question has no wish now.
#[gtk::test]
fn up_gives_the_undone_article_up_after_an_old_left() {
    let shown = open_articles(2);
    shown.tester.send_input(Input::Select(ItemId(1)));
    wait_until("the article", || shown.selected() == Some(ItemId(1)));
    crate::testing::display::settle();
    let gate = shown.script.on.item.hold();
    shown.tester.send_input(Input::Left(ItemId(1)));
    wait_until("the question", || {
        gate.waiting() == 1 && shown.selected() == Some(ItemId(2))
    });
    shown.tester.process_events();
    shown.tester.send_input(Input::GiveUp);
    shown.tester.process_events();
    gate.answer(row_in_the_world(&shown, 1));
    crate::testing::display::settle();
    assert_eq!(selected_title(&shown).as_deref(), Some("Article 2"));
}

/// The undone article is the only one: never a reader without a choice.
#[gtk::test]
fn the_only_article_undone_and_told_to_have_left_stays_chosen() {
    let shown = open_articles(1);
    shown.tester.send_input(Input::Select(ItemId(1)));
    wait_until("the article", || shown.selected() == Some(ItemId(1)));
    crate::testing::display::settle();
    shown.outputs();
    shown.tester.send_input(Input::Left(ItemId(1)));
    crate::testing::display::settle();
    assert_eq!(shown.selected(), Some(ItemId(1)));
    let outputs = shown.outputs();
    assert!(
        matches!(outputs.last(), Some(Output::Selected(Some(_)))),
        "{outputs:?}"
    );
}

/// A sync (reload) in the middle.
#[gtk::test]
fn a_reload_in_the_middle_asks_the_core_at_most_twice() {
    let shown = open_articles(5);
    shown.tester.send_input(Input::Select(ItemId(3)));
    wait_until("the article", || shown.selected() == Some(ItemId(3)));
    crate::testing::display::settle();
    let times = shown.script.on.item.times();
    archive_in_the_world(&shown, 3, true);
    shown.say(Event::Reload);
    wait_until("gone", || shown.held() == 4);
    archive_in_the_world(&shown, 3, false);
    shown.say(Event::Reload);
    crate::testing::display::settle();
    wait_until("back", || shown.held() == 5);
    crate::testing::display::settle();
    assert!(shown.script.on.item.times() - times <= 2);
    // A reload is not news of one article: the choice stays where it went.
    assert_eq!(selected_title(&shown).as_deref(), Some("Article 2"));
}
