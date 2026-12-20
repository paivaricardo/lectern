// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The Move to Folder… popover, on a scripted door in front of a real core in
//! memory: what it lists for each article, what a choice does, the search, and
//! what an event does to it while it is open.

use std::sync::Arc;
use std::time::{Duration, Instant};

use lectern_core::facade::input::Name;
use lectern_core::library::types::Folder;
use lectern_core::library::LibraryError;
use relm4::{adw, gtk};

use super::*;
use crate::contract::{AppCore, Button, FolderId, Notice};
use crate::core::words as sentences;
use crate::testing::display::{
    press, processor_time, start_application, type_char, wait_for_frames, wait_until,
};
use crate::testing::fixture::{sample, Fixture, Notices};
use crate::testing::scripted::Script;
use crate::testing::widget_inspection::find_all_descendants_by_type;
use crate::testing::ComponentTester;
use gtk::gdk::{Key, ModifierType};

/// The popover, hung from a button of a window as it hangs from More Actions,
/// with a scripted core, or the real one.
struct Rig {
    popover: ComponentTester<MoveToFolder>,
    /// Who has the keyboard when the popover is asked for.
    before: gtk::Button,
    button: gtk::Button,
    elsewhere: gtk::Button,
    window: adw::ApplicationWindow,
    notices: Notices,
    script: Arc<Script>,
    /// The real core, to change the library and to look at it.
    real: AppCore,
    fixture: Fixture,
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.popover.widget().popdown();
        self.popover.widget().unparent();
        self.window.destroy();
    }
}

fn rig() -> Rig {
    rig_with(Fixture::with_library(), false)
}

fn rig_real() -> Rig {
    rig_with(Fixture::with_library(), true)
}

fn rig_with(fixture: Fixture, real: bool) -> Rig {
    let app = start_application();
    let (scripted, script) = fixture.scripted();
    let core = if real { fixture.core() } else { scripted };
    let (toasts, notices) = Notices::collect();
    let popover = ComponentTester::<MoveToFolder>::launch(MoveInit {
        services: Services {
            core: core.clone(),
            toasts,
        },
    });
    let window = adw::ApplicationWindow::new(&app);
    // What has the keyboard before the popover opens, as a row of the list
    // does, and the button it hangs from, as More Actions.
    let before = gtk::Button::with_label("A row of the list");
    let button = gtk::Button::with_label("More Actions");
    let elsewhere = gtk::Button::with_label("Elsewhere");
    let content = gtk::Box::new(gtk::Orientation::Vertical, 6);
    content.append(&before);
    content.append(&button);
    content.append(&elsewhere);
    window.set_content(Some(&content));
    popover.widget().set_parent(&button);
    before.grab_focus();
    window.present();
    wait_until("the window", || window.is_mapped());
    wait_for_frames(&window, 2);
    wait_until("the keyboard on the row", || {
        gtk::prelude::GtkWindowExt::focus(&window).as_ref() == Some(before.upcast_ref())
    });
    Rig {
        popover,
        before,
        button,
        elsewhere,
        window,
        notices,
        script,
        real: fixture.core(),
        fixture,
    }
}

impl Rig {
    fn send(&self, input: MoveInput) {
        self.popover.send_input(input);
        self.popover.process_events();
    }

    fn item(&self, title: &str) -> ItemId {
        self.fixture.row(title).item.id
    }

    fn visible(&self) -> bool {
        self.popover.widget().is_visible()
    }

    /// Chooses an article and asks to open the popover on it.
    fn open_on(&self, title: &str) {
        let item = self.item(title);
        self.send(MoveInput::Item(Some(item)));
        self.send(MoveInput::Action(Id::MoveToFolder));
        wait_until("the popover", || {
            self.popover.process_events();
            self.visible()
        });
        wait_for_frames(&self.window, 2);
    }

    /// Who has the keyboard, in the window.
    fn focus(&self) -> Option<gtk::Widget> {
        self.popover.widget().root().and_then(|root| root.focus())
    }

    /// Waits until the keyboard is in the popover, and types what the person
    /// types, key by key.
    fn type_text(&self, text: &str) {
        wait_until("the keyboard in the search", || {
            self.focus()
                .is_some_and(|focus| focus.is_ancestor(&self.search()))
        });
        for typed in text.chars() {
            type_char(typed);
        }
        self.popover.process_events();
    }

    /// A key, for the window with the keyboard.
    fn key(&self, key: Key) {
        press(key, ModifierType::empty());
        self.popover.process_events();
    }

    fn rows(&self) -> Vec<gtk::ListBoxRow> {
        find_all_descendants_by_type::<gtk::ListBoxRow>(self.popover.widget())
    }

    /// What the lines say, in order, whatever the search hides.
    fn titles(&self) -> Vec<String> {
        self.rows().iter().map(title_of).collect()
    }

    /// What the lines say that are on screen.
    fn shown(&self) -> Vec<String> {
        self.rows()
            .iter()
            .filter(|row| row.is_visible())
            .map(title_of)
            .collect()
    }

    fn checked(&self) -> Vec<String> {
        self.rows()
            .iter()
            .filter(|row| checked(row))
            .map(title_of)
            .collect()
    }

    fn label(&self, class: &str) -> gtk::Label {
        find_all_descendants_by_type::<gtk::Label>(self.popover.widget())
            .into_iter()
            .find(|label| label.has_css_class(class))
            .unwrap_or_else(|| panic!("no label of class {class}"))
    }

    fn search(&self) -> gtk::SearchEntry {
        self.popover.model().parts.search.clone()
    }

    fn row_of(&self, title: &str) -> gtk::ListBoxRow {
        self.rows()
            .into_iter()
            .find(|row| title_of(row) == title)
            .unwrap_or_else(|| panic!("no line says {title:?}"))
    }

    /// Clicks a line, as a pointer or Enter on it would.
    fn choose(&self, title: &str) {
        self.row_of(title).activate();
        self.popover.process_events();
    }

    fn make_folders(&self, titles: &[String]) {
        for title in titles {
            let (core, name) = (self.real.clone(), Name::new(title).expect("a name"));
            self.fixture
                .run(async move { core.create_folder(name).await })
                .expect("a folder");
        }
    }

    fn folders(&self) -> Vec<Folder> {
        let core = self.real.clone();
        self.fixture
            .run(async move { core.folders().await })
            .expect("the folders")
    }

    fn place_of(&self, item: ItemId) -> Destination {
        let core = self.real.clone();
        self.fixture
            .run(async move { core.move_choices(item).await })
            .expect("the choices")
            .current
    }
}

/// The name that a line shows.
fn title_of(row: &gtk::ListBoxRow) -> String {
    find_all_descendants_by_type::<gtk::Label>(row)
        .first()
        .map(|label| label.label().to_string())
        .expect("a line has a label")
}

/// Whether a line has its check.
fn checked(row: &gtk::ListBoxRow) -> bool {
    find_all_descendants_by_type::<gtk::Image>(row)
        .first()
        .is_some_and(gtk::prelude::WidgetExt::is_visible)
}

fn titles(strings: &[&str]) -> Vec<String> {
    strings.iter().map(|&s| s.to_owned()).collect()
}

/// A library with `count` folders more, named "Shelf 001" and so on.
fn shelves(count: usize) -> Vec<String> {
    (1..=count).map(|n| format!("Shelf {n:03}")).collect()
}

// --- What it lists ------------------------------------------------------------

#[gtk::test]
fn an_article_on_instapaper_sees_inbox_and_the_folders_there_and_is_told_why_not_the_rest() {
    let rig = rig();

    rig.open_on(sample::IN_THE_WORK_FOLDER);

    assert_eq!(
        rig.titles(),
        ["Inbox", "Work"],
        "Kept here is only in Lectern"
    );
    assert_eq!(rig.checked(), ["Work"], "where it is");
    let hint = rig.label("folders-hint");
    assert!(hint.is_visible());
    assert_eq!(
        hint.label(),
        "This article is on Instapaper, so it goes only into the folders there."
    );
    assert_eq!(rig.label("folders-heading").label(), "Move to Folder");
}

#[gtk::test]
fn an_article_only_in_lectern_sees_every_folder_and_no_line_about_the_others() {
    let rig = rig();

    rig.open_on(sample::DOCUMENT);

    assert_eq!(rig.titles(), ["Inbox", "Work", "Kept here"]);
    assert_eq!(rig.checked(), ["Inbox"]);
    assert!(!rig.label("folders-hint").is_visible());
}

#[gtk::test]
fn on_an_archived_article_no_line_is_checked() {
    let rig = rig();

    rig.open_on(sample::NOT_DOWNLOADED);

    assert_eq!(rig.titles(), ["Inbox", "Work"]);
    assert_eq!(rig.checked(), Vec::<String>::new());
}

#[gtk::test]
fn the_lines_have_a_name_for_a_screen_reader_and_the_checked_one_says_it_is_the_chosen() {
    let rig = rig();
    rig.open_on(sample::IN_THE_WORK_FOLDER);

    for row in rig.rows() {
        assert!(
            gtk::test_accessible_has_property(&row, gtk::AccessibleProperty::Label),
            "{}",
            title_of(&row)
        );
    }
    assert!(gtk::test_accessible_has_state(
        &rig.row_of("Work"),
        gtk::AccessibleState::Selected
    ));
    assert!(!gtk::test_accessible_has_state(
        &rig.row_of("Inbox"),
        gtk::AccessibleState::Selected
    ));
}

#[gtk::test]
fn it_asks_the_core_every_time_it_opens_and_shows_what_it_is_now() {
    let rig = rig_real();
    let item = rig.item(sample::PLAIN);
    rig.open_on(sample::PLAIN);
    assert_eq!(rig.checked(), ["Inbox"]);
    rig.popover.widget().popdown();
    wait_until("the popover to close", || !rig.visible());

    // Moved elsewhere meanwhile.
    let (core, work) = (rig.real.clone(), rig.fixture.folder(sample::WORK).id);
    rig.fixture
        .run(async move { core.move_to(item, Destination::Folder(work)).await })
        .expect("moved");
    rig.send(MoveInput::Action(Id::MoveToFolder));
    wait_until("the popover", || {
        rig.popover.process_events();
        rig.visible()
    });

    assert_eq!(rig.checked(), ["Work"]);
}

#[gtk::test]
fn it_asks_the_core_for_the_article_it_was_given_and_each_time() {
    let rig = rig();
    rig.open_on(sample::PLAIN);
    rig.popover.widget().popdown();
    wait_until("the popover to close", || !rig.visible());
    rig.send(MoveInput::Action(Id::MoveToFolder));
    wait_until("the second ask", || {
        rig.popover.process_events();
        rig.script.on.move_choices.times() == 2
    });

    assert_eq!(
        rig.script.on.move_choices.asked(),
        [rig.item(sample::PLAIN), rig.item(sample::PLAIN)]
    );
}

#[gtk::test]
fn a_question_that_fails_is_a_toast_in_the_words_of_the_core_and_nothing_opens() {
    let rig = rig();
    rig.script.on.move_choices.fail(FacadeError::Closed);
    rig.send(MoveInput::Item(Some(rig.item(sample::PLAIN))));

    rig.send(MoveInput::Action(Id::MoveToFolder));

    rig.notices.wait_for(1);
    assert_eq!(
        rig.notices.all(),
        [Notice::plain(sentences::sentence(&FacadeError::Closed))]
    );
    assert!(!rig.visible());
}

#[gtk::test]
fn without_an_article_it_does_not_open() {
    let rig = rig();

    rig.send(MoveInput::Action(Id::MoveToFolder));
    crate::testing::display::run_for(Duration::from_millis(80));

    assert!(!rig.visible());
    assert_eq!(rig.script.on.move_choices.times(), 0);
}

#[gtk::test]
fn another_article_closes_it_and_forgets_what_was_asked() {
    let rig = rig();
    rig.open_on(sample::PLAIN);

    rig.send(MoveInput::Item(Some(rig.item(sample::FAVORITE_ON_THE_WAY))));

    wait_until("the popover to close", || !rig.visible());
}

#[gtk::test]
fn an_answer_about_the_article_before_does_not_open_the_popover_on_the_next_one() {
    let rig = rig();
    let gate = rig.script.on.move_choices.hold();
    rig.send(MoveInput::Item(Some(rig.item(sample::PLAIN))));
    rig.send(MoveInput::Action(Id::MoveToFolder));
    wait_until("the ask", || gate.arrived() == 1);

    rig.send(MoveInput::Item(Some(rig.item(sample::DOCUMENT))));
    gate.answer(MoveChoices {
        current: Destination::Inbox,
        folders: Vec::new(),
    });
    crate::testing::display::run_for(Duration::from_millis(80));

    assert!(!rig.visible());
}

#[gtk::test]
fn the_focus_starts_on_the_line_where_the_article_is() {
    let rig = rig();
    rig.open_on(sample::IN_THE_WORK_FOLDER);

    wait_until("the focus on a line", || {
        rig.popover
            .widget()
            .root()
            .and_then(|root| root.focus())
            .is_some_and(|focus| {
                focus
                    .ancestor(gtk::ListBoxRow::static_type())
                    .and_downcast::<gtk::ListBoxRow>()
                    .is_some_and(|row| title_of(&row) == "Work")
            })
    });
}

// --- What a choice does ------------------------------------------------------------

#[gtk::test]
fn a_choice_closes_the_popover_at_once_and_the_core_answers_later() {
    let rig = rig();
    let gate = rig.script.on.move_to.hold();
    rig.open_on(sample::PLAIN);

    rig.choose("Work");

    wait_until("the popover to close", || {
        rig.popover.process_events();
        !rig.visible()
    });
    wait_until("the ask", || gate.arrived() == 1);
    assert_eq!(
        rig.script.on.move_to.asked(),
        [(
            rig.item(sample::PLAIN),
            Destination::Folder(rig.fixture.folder(sample::WORK).id)
        )]
    );
    assert_eq!(rig.notices.all(), [], "the toast waits for the answer");
    gate.answer(None);
}

#[gtk::test]
fn the_toast_of_a_move_says_where_with_undo_and_the_article_is_there() {
    let rig = rig_real();
    let plain = rig.item(sample::PLAIN);
    rig.open_on(sample::PLAIN);

    rig.choose("Work");

    rig.notices.wait_for(1);
    let notice = rig.notices.all().remove(0);
    assert_eq!(notice.text, "Article moved to Work");
    let Some(Button::Undo(undo)) = notice.button else {
        panic!("the toast has an Undo");
    };
    assert!(rig.real.can_undo(undo));
    assert_eq!(
        rig.place_of(plain),
        Destination::Folder(rig.fixture.folder(sample::WORK).id)
    );
}

#[gtk::test]
fn inbox_in_the_list_is_the_move_to_inbox_of_the_table() {
    let rig = rig_real();
    let item = rig.item(sample::IN_THE_WORK_FOLDER);
    rig.open_on(sample::IN_THE_WORK_FOLDER);

    rig.choose("Inbox");

    rig.notices.wait_for(1);
    assert_eq!(rig.notices.all()[0].text, "Article moved to Inbox");
    assert_eq!(rig.place_of(item), Destination::Inbox);
}

#[gtk::test]
fn the_line_where_the_article_is_closes_the_popover_and_says_nothing() {
    let rig = rig();
    rig.open_on(sample::IN_THE_WORK_FOLDER);

    rig.choose("Work");

    wait_until("the popover to close", || {
        rig.popover.process_events();
        !rig.visible()
    });
    crate::testing::display::run_for(Duration::from_millis(80));
    assert_eq!(rig.script.on.move_to.times(), 0);
    assert_eq!(rig.notices.all(), []);
}

#[gtk::test]
fn a_move_that_fails_is_a_toast_with_the_sentence_and_no_undo() {
    let rig = rig();
    rig.script
        .on
        .move_to
        .fail(FacadeError::Library(LibraryError::NotFound));
    rig.open_on(sample::PLAIN);

    rig.choose("Work");

    rig.notices.wait_for(1);
    assert_eq!(
        rig.notices.all(),
        [Notice::plain(sentences::sentence(&FacadeError::Library(
            LibraryError::NotFound
        )))]
    );
}

#[gtk::test]
fn a_line_chosen_as_the_list_goes_on_to_another_article_moves_neither() {
    let rig = rig();
    rig.open_on(sample::PLAIN);
    let next = rig.item(sample::FAVORITE_ON_THE_WAY);

    // Both are in the queue: the sync takes the article away and the list goes
    // on to the next one, as the person presses Enter on a line.
    rig.popover.send_input(MoveInput::Item(Some(next)));
    rig.popover.send_input(MoveInput::Picked(1));
    rig.popover.process_events();
    crate::testing::display::run_for(Duration::from_millis(80));

    assert_eq!(rig.script.on.move_to.asked(), []);
    assert!(!rig.visible());
}

#[gtk::test]
fn one_opening_is_one_choice_however_many_times_enter_is_pressed() {
    let rig = rig();
    rig.open_on(sample::PLAIN);

    rig.popover.send_input(MoveInput::Picked(1));
    rig.popover.send_input(MoveInput::Picked(1));
    rig.popover.process_events();
    wait_until("the ask", || rig.script.on.move_to.times() > 0);
    crate::testing::display::run_for(Duration::from_millis(80));

    assert_eq!(rig.script.on.move_to.times(), 1);
}

// --- The search ------------------------------------------------------------------

#[gtk::test]
fn enter_in_an_empty_search_chooses_nothing_also_after_a_text_was_erased() {
    let rig = rig();
    rig.make_folders(&shelves(12));
    rig.open_on(sample::ONLY_HERE_IN_A_FOLDER);
    rig.type_text("s");
    rig.key(Key::BackSpace);
    assert_eq!(rig.search().text(), "");

    rig.key(Key::Return);
    crate::testing::display::run_for(Duration::from_millis(80));

    assert_eq!(rig.script.on.move_to.asked(), [], "Inbox is only the first");
    assert!(rig.visible());
}

#[gtk::test]
fn the_search_is_there_with_more_than_eight_folders_and_not_with_eight() {
    let rig = rig();
    rig.make_folders(&shelves(6));
    rig.open_on(sample::DOCUMENT);
    assert_eq!(
        rig.titles().len(),
        9,
        "Inbox, Work, Kept here and six shelves"
    );
    assert!(!rig.search().is_visible());
    rig.popover.widget().popdown();
    wait_until("the popover to close", || !rig.visible());

    rig.make_folders(&shelves(7)[6..]);
    rig.send(MoveInput::Action(Id::MoveToFolder));
    wait_until("the popover", || {
        rig.popover.process_events();
        rig.visible()
    });

    assert!(rig.search().is_visible());
    assert_eq!(
        rig.titles().len(),
        10,
        "Inbox, Work, Kept here and seven shelves"
    );
}

#[gtk::test]
fn the_search_keeps_the_lines_that_have_the_text_in_any_case() {
    let rig = rig();
    rig.make_folders(&shelves(20));
    rig.open_on(sample::DOCUMENT);

    rig.search().set_text("  SHELF 01");
    rig.popover.process_events();

    assert_eq!(rig.shown().len(), 10, "Shelf 010 to Shelf 019");
    assert!(rig
        .shown()
        .iter()
        .all(|title| title.starts_with("Shelf 01")));
    assert!(!rig.label("folders-note").is_visible());
}

#[gtk::test]
fn a_search_with_no_match_says_so_and_a_real_enter_chooses_nothing() {
    let rig = rig();
    rig.make_folders(&shelves(12));
    rig.open_on(sample::DOCUMENT);

    rig.type_text("zzz");
    rig.key(Key::Return);

    assert_eq!(rig.shown(), Vec::<String>::new());
    assert!(rig.label("folders-note").is_visible());
    assert_eq!(rig.script.on.move_to.times(), 0);
    assert!(rig.visible(), "the popover stays");
}

#[gtk::test]
fn typed_keys_and_a_real_enter_choose_the_first_line_that_the_search_keeps() {
    let rig = rig();
    rig.make_folders(&shelves(12));
    rig.open_on(sample::DOCUMENT);
    let wanted = rig
        .folders()
        .into_iter()
        .find(|f| f.title == "Shelf 007")
        .expect("it")
        .id;

    rig.type_text("007");
    assert_eq!(rig.shown(), ["Shelf 007"]);
    rig.key(Key::Return);

    wait_until("the popover to close", || {
        rig.popover.process_events();
        !rig.visible()
    });
    wait_until("the ask", || rig.script.on.move_to.times() == 1);
    assert_eq!(
        rig.script.on.move_to.asked(),
        [(rig.item(sample::DOCUMENT), Destination::Folder(wanted))]
    );
}

/// What the ask for a move says the article goes to, as a folder title.
fn asked_title(rig: &Rig) -> String {
    wait_until("the ask", || {
        rig.popover.process_events();
        rig.script.on.move_to.times() == 1
    });
    let asked = rig.script.on.move_to.asked();
    rig.folders()
        .into_iter()
        .find(|f| Destination::Folder(f.id) == asked[0].1)
        .expect("a folder")
        .title
}

#[gtk::test]
fn the_real_down_arrow_goes_from_the_search_to_the_lines_that_stay_and_enter_chooses_the_one() {
    let rig = rig();
    rig.make_folders(&shelves(12));
    rig.open_on(sample::DOCUMENT);
    rig.type_text("00");

    // The lines that the search hides are not on the way.
    rig.key(Key::Down);
    rig.key(Key::Down);
    assert_eq!(
        focused_title(&rig).as_deref(),
        Some("Shelf 002"),
        "the first line kept, then the second"
    );
    rig.key(Key::Return);

    assert_eq!(asked_title(&rig), "Shelf 002");
}

#[gtk::test]
fn ctrl_g_walks_the_line_that_enter_chooses_and_the_keyboard_stays_in_the_search() {
    let rig = rig();
    rig.make_folders(&shelves(12));
    rig.open_on(sample::DOCUMENT);
    rig.type_text("00");

    press(Key::g, ModifierType::CONTROL_MASK);
    press(Key::g, ModifierType::CONTROL_MASK);
    rig.popover.process_events();
    assert!(rig
        .focus()
        .is_some_and(|focus| focus.is_ancestor(&rig.search())));
    rig.key(Key::Return);

    assert_eq!(asked_title(&rig), "Shelf 003", "two steps from the first");
}

#[gtk::test]
fn the_real_arrows_walk_the_lines_without_a_search_and_enter_chooses_the_one_in_focus() {
    let rig = rig();
    rig.open_on(sample::DOCUMENT);
    wait_until("the keyboard on Inbox, where the article is", || {
        focused_title(&rig).as_deref() == Some("Inbox")
    });

    rig.key(Key::Down);
    wait_until("the keyboard on Work", || {
        focused_title(&rig).as_deref() == Some("Work")
    });
    rig.key(Key::Return);

    wait_until("the ask", || {
        rig.popover.process_events();
        rig.script.on.move_to.times() == 1
    });
    assert_eq!(
        rig.script.on.move_to.asked(),
        [(
            rig.item(sample::DOCUMENT),
            Destination::Folder(rig.fixture.folder(sample::WORK).id)
        )]
    );
}

#[gtk::test]
fn escape_closes_the_popover_asks_nothing_and_gives_the_keyboard_back() {
    let rig = rig();
    rig.open_on(sample::DOCUMENT);

    rig.key(Key::Escape);

    wait_until("the popover to close", || {
        rig.popover.process_events();
        !rig.visible()
    });
    assert_eq!(rig.script.on.move_to.times(), 0);
    wait_until("the keyboard back on the row", || {
        rig.popover.process_events();
        rig.focus().as_ref() == Some(rig.before.upcast_ref())
    });
}

#[gtk::test]
fn a_choice_by_enter_gives_the_keyboard_back_to_who_had_it_and_not_to_the_button() {
    let rig = rig();
    rig.open_on(sample::DOCUMENT);
    wait_until("the keyboard on a line", || focused_title(&rig).is_some());

    rig.key(Key::Return);

    wait_until("the popover to close", || {
        rig.popover.process_events();
        !rig.visible()
    });
    wait_until("the keyboard back on the row", || {
        rig.popover.process_events();
        rig.focus().as_ref() == Some(rig.before.upcast_ref())
    });
    assert_ne!(rig.focus().as_ref(), Some(rig.button.upcast_ref()));
}

#[gtk::test]
fn a_keyboard_that_went_to_a_third_widget_is_not_pulled_back() {
    let rig = rig();
    rig.open_on(sample::DOCUMENT);

    // The person goes on to another widget of the window (a click) as the
    // popover closes: the keyboard is not where GTK left it.
    rig.popover.widget().popdown();
    rig.elsewhere.grab_focus();

    wait_until("the popover to close", || {
        rig.popover.process_events();
        !rig.visible()
    });
    crate::testing::display::run_for(Duration::from_millis(80));
    assert_eq!(rig.focus().as_ref(), Some(rig.elsewhere.upcast_ref()));
}

#[gtk::test]
fn an_answer_that_nobody_waits_for_does_not_open_the_popover() {
    let rig = rig();
    rig.send(MoveInput::Item(Some(rig.item(sample::DOCUMENT))));
    let other = Latest::default();
    other.ask();
    let old = other.ask();
    let choices = MoveChoices {
        current: Destination::Inbox,
        folders: Vec::new(),
    };

    rig.send(MoveInput::Choices(old, Why::Opening, Ok(Private(choices))));

    assert!(!rig.visible());
}

#[gtk::test]
fn only_what_is_about_the_folders_or_this_article_asks_again_while_it_is_open() {
    let rig = rig();
    rig.open_on(sample::DOCUMENT);
    assert_eq!(rig.script.on.move_choices.times(), 1);
    let other = rig.item(sample::PLAIN);
    let this = rig.item(sample::DOCUMENT);

    rig.send(MoveInput::Core(Event::Undo(None)));
    rig.send(MoveInput::Core(Event::Articles(Articles::Changed {
        items: vec![other],
    })));
    crate::testing::display::run_for(Duration::from_millis(80));
    assert_eq!(rig.script.on.move_choices.times(), 1, "nothing of it");

    rig.send(MoveInput::Core(Event::Articles(Articles::Changed {
        items: vec![other, this],
    })));
    wait_until("the second ask", || {
        rig.popover.process_events();
        rig.script.on.move_choices.times() == 2
    });
}

#[gtk::test]
fn tab_stays_inside_the_popover_while_it_is_open() {
    let rig = rig();
    rig.make_folders(&shelves(12));
    rig.open_on(sample::DOCUMENT);
    rig.type_text("");

    rig.key(Key::Tab);
    rig.key(Key::Tab);

    assert!(rig.visible());
    assert!(rig
        .focus()
        .is_some_and(|focus| focus.is_ancestor(rig.popover.widget())));
}

#[gtk::test]
fn the_search_starts_empty_every_time_and_has_the_focus() {
    let rig = rig();
    rig.make_folders(&shelves(12));
    rig.open_on(sample::DOCUMENT);
    rig.search().set_text("shelf 003");
    rig.popover.process_events();
    rig.popover.widget().popdown();
    wait_until("the popover to close", || !rig.visible());

    rig.send(MoveInput::Action(Id::MoveToFolder));
    wait_until("the popover", || {
        rig.popover.process_events();
        rig.visible()
    });

    assert_eq!(rig.search().text(), "");
    assert_eq!(
        rig.shown().len(),
        15,
        "Inbox, Work, Kept here and twelve shelves"
    );
    wait_until("the focus in the search", || {
        rig.popover
            .widget()
            .root()
            .and_then(|root| root.focus())
            .is_some_and(|focus| focus.is_ancestor(&rig.search()))
    });
}

// --- Many folders, and odd names --------------------------------------------------

#[gtk::test]
fn the_popover_has_the_width_of_the_design_whatever_the_names() {
    let rig = rig();
    for title in [sample::DOCUMENT, sample::IN_THE_WORK_FOLDER] {
        rig.open_on(title);
        let held = rig.popover.widget().child().expect("what it holds");
        assert_eq!(held.width(), 280, "{title}");
        rig.popover.widget().popdown();
        wait_until("the popover to close", || {
            rig.popover.process_events();
            !rig.visible()
        });
    }
}

#[gtk::test]
fn two_hundred_folders_scroll_and_open_in_less_than_a_tenth_of_a_second() {
    let rig = rig();
    rig.make_folders(&shelves(200));
    let item = rig.item(sample::DOCUMENT);
    rig.send(MoveInput::Item(Some(item)));

    // What the design promises is work: the processor time that the thread of
    // the screen spends, and not the time that goes by while the machine is
    // busy with other things or the display is slow to acknowledge a frame.
    // Where the kernel does not count it, the clock of the wall is used. The
    // best of three, since the first opening warms up the styles.
    let mut best = Duration::MAX;
    for _ in 0..3 {
        let (clock, cpu) = (Instant::now(), processor_time());
        rig.send(MoveInput::Action(Id::MoveToFolder));
        wait_until("the popover", || {
            rig.popover.process_events();
            rig.visible()
        });
        let spent = match (cpu, processor_time()) {
            (Some(before), Some(after)) => after.saturating_sub(before),
            _ => clock.elapsed(),
        };
        best = best.min(spent);
        rig.popover.widget().popdown();
        wait_until("the popover to close", || !rig.visible());
    }

    assert!(best < Duration::from_millis(100), "{best:?}");
    rig.send(MoveInput::Action(Id::MoveToFolder));
    wait_until("the popover", || {
        rig.popover.process_events();
        rig.visible()
    });
    wait_for_frames(&rig.window, 2);
    assert_eq!(
        rig.titles().len(),
        203,
        "Inbox, Work, Kept here and 200 shelves"
    );
    let scroller = rig.popover.model().parts.scroller.clone();
    assert!(
        scroller.height() <= scroller.max_content_height(),
        "{} of {}",
        scroller.height(),
        scroller.max_content_height()
    );
    assert!(
        scroller.vadjustment().upper() > scroller.vadjustment().page_size(),
        "it scrolls"
    );
}

#[gtk::test]
fn names_are_text_cut_at_the_end_with_the_whole_name_in_the_tooltip() {
    let rig = rig();
    let odd = titles(&[
        "<b>Bold</b> & <i>more</i>",
        "{} %s ${HOME}",
        "He said \"no\", she said ‘yes’",
        "Café 🌍🚀",
        "مقالات للقراءة لاحقا",
        "a name that goes on and on and on and on and on and on and on and on",
    ]);
    rig.make_folders(&odd);
    rig.open_on(sample::DOCUMENT);

    for name in &odd {
        let row = rig.row_of(name);
        let label = find_all_descendants_by_type::<gtk::Label>(&row)
            .into_iter()
            .next()
            .expect("a label");
        assert_eq!(label.label(), name.as_str());
        assert!(!label.uses_markup(), "{name}");
        assert_eq!(label.ellipsize(), gtk::pango::EllipsizeMode::End);
        assert_eq!(row.tooltip_text().as_deref(), Some(name.as_str()));
    }
}

#[gtk::test]
fn a_name_that_looks_like_markup_is_in_the_toast_as_it_is() {
    let rig = rig_real();
    rig.make_folders(&titles(&["<b>Bold</b> & “q”"]));
    rig.open_on(sample::DOCUMENT);

    rig.choose("<b>Bold</b> & “q”");

    rig.notices.wait_for(1);
    assert_eq!(
        rig.notices.all()[0].text,
        "Article moved to <b>Bold</b> & “q”"
    );
}

// --- Events while it is open -------------------------------------------------------

fn focused_title(rig: &Rig) -> Option<String> {
    rig.popover
        .widget()
        .root()
        .and_then(|root| root.focus())
        .and_then(|focus| focus.ancestor(gtk::ListBoxRow::static_type()))
        .and_downcast::<gtk::ListBoxRow>()
        .map(|row| title_of(&row))
}

#[gtk::test]
fn a_folder_renamed_while_it_is_open_changes_the_line_and_the_focus_stays_on_it() {
    let rig = rig();
    rig.open_on(sample::DOCUMENT);
    let kept = rig.fixture.folder(sample::KEPT_HERE);
    rig.row_of("Kept here").grab_focus();
    wait_until("the focus on the line", || {
        focused_title(&rig).as_deref() == Some("Kept here")
    });

    let (core, name) = (rig.real.clone(), Name::new("Garden notes").expect("a name"));
    rig.fixture
        .run(async move { core.rename_folder(kept.id, name).await })
        .expect("renamed");

    wait_until("the new name in the list", || {
        rig.popover.process_events();
        rig.titles().contains(&"Garden notes".to_owned())
    });
    assert_eq!(rig.titles(), ["Inbox", "Work", "Garden notes"]);
    wait_until("the focus on the same line", || {
        focused_title(&rig).as_deref() == Some("Garden notes")
    });
    assert!(rig.visible());
}

#[gtk::test]
fn a_new_folder_while_it_is_open_joins_the_list_and_the_text_of_the_search_stays() {
    let rig = rig();
    rig.make_folders(&shelves(12));
    rig.open_on(sample::DOCUMENT);
    rig.search().set_text("shelf 01");
    rig.popover.process_events();
    assert_eq!(rig.shown().len(), 3, "Shelf 010 to 012");

    rig.make_folders(&titles(&["Shelf 015"]));

    wait_until("the new line", || {
        rig.popover.process_events();
        rig.titles().contains(&"Shelf 015".to_owned())
    });
    assert_eq!(rig.search().text(), "shelf 01");
    assert!(rig.shown().contains(&"Shelf 015".to_owned()));
    assert!(!rig.shown().contains(&"Shelf 003".to_owned()));
}

#[gtk::test]
fn a_folder_deleted_while_it_is_open_leaves_the_list_and_the_focus_goes_to_its_neighbor() {
    let rig = rig();
    rig.open_on(sample::DOCUMENT);
    let work = rig.fixture.folder(sample::WORK);
    rig.row_of("Work").grab_focus();
    wait_until("the focus on the line", || {
        focused_title(&rig).as_deref() == Some("Work")
    });

    let core = rig.real.clone();
    rig.fixture
        .run(async move { core.delete_folder(work.id).await })
        .expect("deleted");

    wait_until("the line to go", || {
        rig.popover.process_events();
        !rig.titles().contains(&"Work".to_owned())
    });
    assert!(rig.visible());
    wait_until("the focus on a line", || focused_title(&rig).is_some());
}

#[gtk::test]
fn the_popover_closes_when_the_article_is_deleted_while_it_is_open() {
    let rig = rig();
    rig.open_on(sample::PLAIN);
    let item = rig.item(sample::PLAIN);

    let core = rig.real.clone();
    rig.fixture
        .run(async move { core.delete(item).await })
        .expect("deleted");

    wait_until("the popover to close", || {
        rig.popover.process_events();
        !rig.visible()
    });
    assert_eq!(rig.notices.all(), [], "nothing to say: the article is gone");
}

#[gtk::test]
fn a_failed_refresh_while_it_is_open_keeps_what_is_shown() {
    let rig = rig();
    rig.open_on(sample::DOCUMENT);
    rig.script.on.move_choices.fail(FacadeError::Offline);

    rig.send(MoveInput::Core(Event::Folders));
    wait_until("the refresh to be asked", || {
        rig.popover.process_events();
        rig.script.on.move_choices.times() == 2
    });
    crate::testing::display::run_for(Duration::from_millis(60));

    assert_eq!(rig.titles(), ["Inbox", "Work", "Kept here"]);
    assert!(rig.visible());
    assert_eq!(rig.notices.all(), []);
}

#[gtk::test]
fn the_messages_never_show_a_name_when_they_are_printed() {
    let secret = Folder {
        id: FolderId(1),
        residence: lectern_core::library::types::Residence::Local,
        remote_id: None,
        title: "SECRET-NAME-OF-A-FOLDER".to_owned(),
        position: 1,
    };
    let choices = MoveChoices {
        current: Destination::Inbox,
        folders: vec![lectern_core::facade::row::FolderChoice {
            folder: secret,
            accepts: true,
        }],
    };
    let messages = [
        format!(
            "{:?}",
            MoveInput::Choices(Latest::default().ask(), Why::Opening, Ok(Private(choices)))
        ),
        format!(
            "{:?}",
            MoveInput::Moved(
                Private(Some("SECRET-NAME-OF-A-FOLDER".to_owned())),
                Destination::Inbox,
                Ok(None)
            )
        ),
    ];
    for message in messages {
        assert!(!message.contains("SECRET"), "{message}");
    }
}

// --- Pictures -----------------------------------------------------------------

/// Whether the widget has something to draw yet: a popover is visible and has
/// its size a few frames before that (it fades in).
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

/// The popover by itself (a popover is a surface of its own: the picture of
/// the window does not hold it), in both looks, for each case the design draws:
/// an article on Instapaper, with the line that says why, an article only in
/// Lectern, many folders with the search, and names that are not plain.
#[gtk::test]
fn the_popover_in_pictures() {
    use crate::testing::display::Look;
    use crate::testing::picture;

    let rig = rig();
    rig.make_folders(&titles(&[
        "A name that goes on and on and on and on and on and on",
        "<b>Not bold</b> & Co",
        "Café 🌍🚀",
        "مقالات للقراءة لاحقا",
    ]));
    for (title, name) in [
        (sample::IN_THE_WORK_FOLDER, "folders-move-instapaper"),
        (sample::DOCUMENT, "folders-move-local"),
    ] {
        for look in [Look::Light, Look::Dark] {
            look.apply();
            rig.open_on(title);
            wait_until("the popover to be drawn", || draws(rig.popover.widget()));
            wait_for_frames(rig.popover.widget(), 2);
            let shot = picture::save(rig.popover.widget(), &format!("{name}-{}", look.name()));
            assert!(shot.colors > 5, "{name}: a blank picture");
            rig.popover.widget().popdown();
            wait_until("the popover to close", || {
                rig.popover.process_events();
                !rig.visible()
            });
        }
    }

    rig.make_folders(&shelves(14));
    for look in [Look::Light, Look::Dark] {
        look.apply();
        rig.open_on(sample::DOCUMENT);
        rig.type_text("shelf 01");
        wait_until("the popover to be drawn", || draws(rig.popover.widget()));
        wait_for_frames(rig.popover.widget(), 2);
        let shot = picture::save(
            rig.popover.widget(),
            &format!("folders-move-search-{}", look.name()),
        );
        assert!(shot.colors > 5, "a blank picture");
        rig.popover.widget().popdown();
        wait_until("the popover to close", || {
            rig.popover.process_events();
            !rig.visible()
        });
    }
    Look::Light.apply();
}
