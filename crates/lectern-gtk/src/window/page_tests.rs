// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The page of the article (TAR-076) with the real actions, the real list and
//! the real core in the whole window: what the keys do to the page, and what the
//! page keeps of the place of each article through it.
//!
//! The articles are documents with a long text, so that the view has somewhere
//! to go; the window does not draw them (`draw_content`), but it lays them out.

use lectern_core::facade::answer::Saved;
use lectern_core::facade::input::{Document, Name};
use lectern_core::facade::row::Row;
use lectern_core::facade::FacadeError;
use lectern_core::library::LibraryError;
use relm4::gtk::glib;
use relm4::{adw, gtk};

use gtk::gdk::{Key, ModifierType};

use super::tests::{open_on, window_of};
use super::*;
use crate::contract::ItemId;
use crate::testing::display::{press, resize, run_for, settle, wait_until};
use crate::testing::fixture::Fixture;
use crate::testing::widget_inspection::{
    find_all_descendants_by_css_class, find_all_descendants_by_type, find_descendant_by_type,
};
use crate::testing::ComponentTester;

const NONE: ModifierType = ModifierType::empty();
const CTRL: ModifierType = ModifierType::CONTROL_MASK;

fn long_text() -> String {
    (0..160)
        .map(|n| format!("Paragraph {n}. {}", "Some words of the text. ".repeat(12)))
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// The window on a library of three long documents, with the list in use.
struct Page {
    shell: ComponentTester<Window>,
    window: adw::ApplicationWindow,
    core: AppCore,
    ids: Vec<ItemId>,
}

impl Page {
    fn new() -> Self {
        let fixture = Fixture::new();
        let core = fixture.core();
        let ids = ["one.md", "two.md", "three.md"]
            .into_iter()
            .map(|name| {
                let document = Document::new(name, long_text().as_bytes()).expect("a document");
                let Ok(Saved::New { item, .. }) = fixture.run(core.upload(document)) else {
                    panic!("the document was not saved");
                };
                item
            })
            .collect::<Vec<_>>();
        let shell = open_on(fixture.core(), fixture);
        let window = window_of(&shell);
        resize(&window, 1400, 900);
        let page = Self {
            shell,
            window,
            core,
            ids,
        };
        page.wait("the rows", |it| it.titles() == 3);
        page.shell.model().list.emit(list::Input::Focus);
        settle();
        page
    }

    fn wait(&self, what: &str, condition: impl Fn(&Self) -> bool) {
        wait_until(what, || {
            self.shell.process_events();
            condition(self)
        });
    }

    fn titles(&self) -> usize {
        find_all_descendants_by_css_class(self.shell.model().list.widget(), "list-title")
            .into_iter()
            .filter(WidgetExt::is_mapped)
            .count()
    }

    /// The article that the window says is open.
    fn open(&self) -> Option<ItemId> {
        self.shell.model().item.map(|item| item.id)
    }

    /// The article that the page holds.
    fn shown(&self) -> Option<ItemId> {
        self.shell.model().reader.model().shown()
    }

    fn place(&self) -> f64 {
        self.shell
            .model()
            .reader
            .model()
            .place()
            .expect("a place on screen")
    }

    fn row(&self, item: ItemId) -> Result<Row, FacadeError> {
        glib::MainContext::default().block_on(self.core.item(item))
    }

    /// The place that the core keeps for the article.
    fn stored(&self, item: ItemId) -> Option<f64> {
        self.row(item)
            .ok()
            .and_then(|row| row.item.progress)
            .map(|progress| progress.percentage)
    }

    /// The person chose the article, and its text is built.
    fn select(&self, item: ItemId) {
        self.shell.model().list.emit(list::Input::Select(item));
        self.arrived(item);
    }

    /// Waits until the page holds `item` and its text is laid out.
    fn arrived(&self, item: ItemId) {
        self.wait("the article on the page", |it| {
            it.open() == Some(item) && it.shown() == Some(item) && it.drawn()
        });
        settle();
    }

    fn drawn(&self) -> bool {
        let scroller = self.shell.model().reader.model().scroller();
        let adjustment = scroller.vadjustment();
        scroller.is_mapped() && adjustment.upper() > adjustment.page_size() * 2.0
    }

    fn read_to(&self, fraction: f64) {
        self.shell.model().reader.model().read_to(fraction);
        self.shell.process_events();
        settle();
    }

    /// The core has `place` for the article.
    fn keep(&self, item: ItemId, place: f64) {
        let place = lectern_core::facade::input::Fraction::new(place).expect("a share");
        glib::MainContext::default()
            .block_on(self.core.record_progress(item, place, place))
            .expect("the write");
    }

    fn reader(&self) -> adw::ToolbarView {
        self.shell.model().reader.widget().clone()
    }

    /// The icon of the button of the item buttons that has `icons` for one of
    /// its states, if it shows.
    fn button_with(&self, icons: &[&str]) -> Option<gtk::Button> {
        find_all_descendants_by_type::<gtk::Button>(&self.reader())
            .into_iter()
            .find(|button| {
                button
                    .icon_name()
                    .is_some_and(|icon| icons.contains(&icon.as_str()))
            })
    }

    fn star(&self) -> Option<String> {
        self.button_with(&["star-symbolic", "starred-symbolic"])
            .and_then(|button| button.icon_name())
            .map(|icon| icon.to_string())
    }

    /// A paragraph of the text, to know it again: a text that was built again
    /// has other widgets.
    fn paragraph(&self) -> gtk::Label {
        let scroller = self.shell.model().reader.model().scroller();
        find_all_descendants_by_type::<gtk::Label>(&scroller)
            .into_iter()
            .find(|label| label.text().starts_with("Paragraph"))
            .expect("a paragraph of the text")
    }

    fn chips(&self) -> Vec<String> {
        find_all_descendants_by_css_class(&self.reader(), "tag-chip")
            .into_iter()
            .flat_map(|chip| find_all_descendants_by_type::<gtk::Label>(&chip))
            .map(|label| label.text().to_string())
            .collect()
    }
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 0.01
}

#[gtk::test]
fn a_takes_the_article_away_the_next_opens_at_its_own_place_and_undo_brings_back_the_one_that_left()
{
    let page = Page::new();
    let (first, second) = (page.ids[0], page.ids[1]);
    for item in &page.ids {
        page.keep(*item, 0.3);
    }
    page.select(first);
    assert!(near(page.place(), 0.3), "its own place: {}", page.place());
    page.read_to(0.6);

    press(Key::a, NONE);

    page.wait("another article", |it| {
        it.open().is_some_and(|open| open != first) && it.shown() == it.open()
    });
    page.wait("the next one drawn", Page::drawn);
    settle();
    assert!(near(page.place(), 0.3), "its own place: {}", page.place());
    page.wait("the place of the one that left, written", |it| {
        it.stored(first).is_some_and(|place| near(place, 0.6))
    });
    assert_ne!(Some(second), None);

    press(Key::z, CTRL);

    page.arrived(first);
    assert!(
        near(page.place(), 0.6),
        "where it was read: {}",
        page.place()
    );
    assert!(!page.row(first).expect("the article").item.archived);
}

#[gtk::test]
fn delete_takes_the_article_away_the_next_opens_at_its_own_place_and_undo_brings_it_back_where_it_was_read(
) {
    let page = Page::new();
    let first = page.ids[0];
    for item in &page.ids {
        page.keep(*item, 0.3);
    }
    page.select(first);
    page.read_to(0.6);

    press(Key::Delete, NONE);

    page.wait("another article", |it| {
        it.open().is_some_and(|open| open != first) && it.shown() == it.open()
    });
    page.wait("the next one drawn", Page::drawn);
    settle();
    assert!(near(page.place(), 0.3), "its own place: {}", page.place());
    assert!(matches!(
        page.row(first),
        Err(FacadeError::Library(LibraryError::NotFound))
    ));

    press(Key::z, CTRL);

    page.arrived(first);
    assert!(
        near(page.place(), 0.6),
        "where it was read: {}",
        page.place()
    );
}

#[gtk::test]
fn an_article_deleted_in_the_middle_of_the_reading_has_its_place_in_the_core_after_undo() {
    let page = Page::new();
    let first = page.ids[0];
    page.keep(first, 0.3);
    page.select(first);
    page.read_to(0.6);
    // At once: the place is said when the article is gone, and is refused.
    press(Key::Delete, NONE);
    page.wait("another article", |it| {
        it.open().is_some_and(|open| open != first) && it.shown() == it.open()
    });

    press(Key::z, CTRL);

    page.arrived(first);
    // With no more reading: the app may be closed now.
    page.wait("the place, in the core", |it| {
        it.stored(first).is_some_and(|place| near(place, 0.6))
    });
}

#[gtk::test]
fn two_deletes_and_two_undos_bring_each_article_back_where_it_was_read() {
    let page = Page::new();
    for item in &page.ids {
        page.keep(*item, 0.3);
    }
    let (first, second) = (page.ids[2], page.ids[1]);
    page.select(first);
    page.read_to(0.6);
    press(Key::Delete, NONE);
    page.arrived(second);
    page.read_to(0.8);
    press(Key::Delete, NONE);
    page.arrived(page.ids[0]);

    press(Key::z, CTRL);
    page.arrived(second);
    assert!(near(page.place(), 0.8), "the second: {}", page.place());
    press(Key::z, CTRL);
    page.arrived(first);
    assert!(near(page.place(), 0.6), "the first: {}", page.place());
    page.wait("both places, in the core", |it| {
        it.stored(first).is_some_and(|place| near(place, 0.6))
            && it.stored(second).is_some_and(|place| near(place, 0.8))
    });
}

#[gtk::test]
fn l_and_a_tag_change_the_buttons_and_the_head_and_neither_builds_the_text_again_nor_moves_it() {
    let page = Page::new();
    let first = page.ids[0];
    page.select(first);
    page.read_to(0.5);
    let before = page.place();
    let text = page.paragraph();
    assert_eq!(page.star().as_deref(), Some("star-symbolic"));
    assert_eq!(page.chips(), Vec::<String>::new());

    press(Key::l, NONE);
    page.wait("the star", |it| {
        it.star().as_deref() == Some("starred-symbolic")
    });
    let name = Name::new("garden").expect("a name");
    let _ = glib::MainContext::default().block_on(page.core.add_tag(first, name));
    page.wait("the chip in the head", |it| it.chips() == ["garden"]);
    run_for(std::time::Duration::from_millis(200));
    settle();

    assert!(near(page.place(), before), "{before} and {}", page.place());
    assert_eq!(page.paragraph(), text, "the text was not built again");
    assert_eq!(page.shown(), Some(first));
}

#[gtk::test]
fn an_article_that_the_sync_takes_away_leaves_a_page_and_buttons_that_tell_the_truth() {
    let page = Page::new();
    let first = page.ids[0];
    page.select(first);
    assert!(page.shell.model().reader.model().buttons_show());

    // The phone deleted it: the core says so, and no key of this window did.
    let _ = glib::MainContext::default().block_on(page.core.delete(first));
    page.wait("the page to let it go", |it| it.shown() != Some(first));
    page.wait("the window to agree", |it| it.open() != Some(first));

    // Whatever the page holds now is what the buttons and the window say.
    page.wait("one truth", |it| it.shown() == it.open());
    let open = page.open();
    assert_eq!(
        page.shell.model().reader.model().buttons_show(),
        open.is_some(),
        "buttons only with an article"
    );
    assert_ne!(open, Some(first));
}

#[gtk::test]
fn an_article_that_the_search_left_open_keeps_its_page_and_its_buttons() {
    let page = Page::new();
    let second = page.ids[1];
    page.select(second);
    page.read_to(0.4);
    let before = page.place();

    // A search whose only result is another article; this one stays open apart.
    press(Key::f, CTRL);
    settle();
    let entry: gtk::SearchEntry =
        find_descendant_by_type(page.shell.model().list.widget()).expect("the entry");
    entry.set_text("three");
    page.wait("the result", |it| it.titles() == 1);
    assert_eq!(page.open(), Some(second), "still in the reader");
    press(Key::Return, NONE);
    settle();

    // The keys are for the article on screen, which is no row of the results.
    press(Key::l, NONE);
    page.wait("its star", |it| {
        it.star().as_deref() == Some("starred-symbolic")
            && it.row(second).is_ok_and(|row| row.item.liked)
    });
    assert!(page.row(page.ids[2]).is_ok_and(|row| !row.item.liked));
    assert_eq!(page.shown(), Some(second));
    assert!(near(page.place(), before));

    // It is not a row of Inbox once archived, and it stays on the page, with
    // the button that says where it goes now.
    let archived = crate::actions::catalog::Id::Archive
        .icon(true)
        .expect("an icon");
    press(Key::a, NONE);
    page.wait("the archive button", |it| {
        it.button_with(&[archived]).is_some() && it.row(second).is_ok_and(|row| row.item.archived)
    });
    assert_eq!(page.shown(), Some(second));
    assert_eq!(page.open(), Some(second));
    assert!(near(page.place(), before));
}

#[gtk::test]
fn the_buttons_are_for_the_article_on_screen_only_and_in_the_narrow_window_they_are_in_the_bar() {
    let page = Page::new();
    let (first, second) = (page.ids[0], page.ids[1]);
    let _ = glib::MainContext::default().block_on(page.core.set_liked(second, true));

    // Wide, with nothing open: no buttons.
    assert!(!page.shell.model().reader.model().buttons_show());
    assert!(!page.reader().reveals_bottom_bars());

    page.select(first);
    assert!(page.shell.model().reader.model().buttons_show());
    assert_eq!(page.star().as_deref(), Some("star-symbolic"));
    let button = page.button_with(&["star-symbolic"]).expect("Favorite");
    assert!(button.is_sensitive() && button.is_mapped());

    page.select(second);
    page.wait("the star of the other", |it| {
        it.star().as_deref() == Some("starred-symbolic")
    });

    // Narrow: the same buttons, in the bar at the bottom.
    resize(&page.window, 400, 800);
    page.wait("the bar", |it| it.reader().reveals_bottom_bars());
    let button = page.button_with(&["starred-symbolic"]).expect("Favorite");
    assert!(button.is_sensitive());
    let bar = page.reader();
    assert!(find_all_descendants_by_type::<gtk::Button>(&bar)
        .iter()
        .any(|b| b.icon_name().as_deref() == Some("starred-symbolic")
            && b.ancestor(adw::HeaderBar::static_type()).is_some()),);
    page.wait("the narrow reader", |it| {
        it.shell.model().reader.model().buttons_show()
    });
}

/// The band "You read further on another device." with the keys alone: Tab
/// reaches its buttons from the article, and after each the keyboard is in the
/// article again, where the reading goes on.
#[gtk::test]
fn the_band_of_another_device_is_used_with_the_keys_and_leaves_the_keyboard_in_the_article() {
    for (width, height) in [(1400, 900), (400, 800)] {
        for (tabs, name) in [(1, "Go There"), (2, "Close")] {
            let page = Page::new();
            resize(&page.window, width, height);
            press(Key::Return, NONE);
            page.wait("an article", |it| it.open().is_some());
            let item = page.open().expect("an article");
            page.arrived(item);
            // The person reads, and another device is further on.
            press(Key::Page_Down, NONE);
            settle();
            let before = page.place();
            page.keep(item, 0.7);
            let band = || {
                find_all_descendants_by_type::<gtk::Button>(&page.reader())
                    .iter()
                    .any(|it| it.label().as_deref() == Some("Go There") && it.is_mapped())
            };
            page.wait("the band", |_| band());
            settle();
            let faults = super::names_tests::faults_under(page.reader().upcast_ref(), "the band");
            assert!(faults.is_empty(), "{faults:#?}");

            for _ in 0..40 {
                press(Key::Tab, NONE);
                let there = GtkWindowExt::focus(&page.window)
                    .and_downcast::<gtk::Button>()
                    .is_some_and(|button| button.label().as_deref() == Some("Go There"));
                if there {
                    break;
                }
            }
            if tabs == 2 {
                press(Key::Tab, NONE);
            }
            press(Key::Return, NONE);
            page.wait("the band to go", |_| !band());
            settle();

            if tabs == 1 {
                assert!(near(page.place(), 0.7), "{width} {name}: {}", page.place());
            } else {
                assert!(near(page.place(), before), "{width} {name}");
            }
            let focus = GtkWindowExt::focus(&page.window).expect("the keyboard");
            assert_eq!(
                focus,
                page.shell.model().reader.model().scroller(),
                "{width} {name}: the keyboard is in the article"
            );
        }
    }
}
