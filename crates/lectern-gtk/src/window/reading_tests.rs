// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The article that is read with the keyboard (`shell.md`, "To Read's keys"):
//! Enter on the list puts the focus on the page of the real reader, and the
//! arrows, the space and Page Down move it from there; the place of the
//! reading stays where it was.

use lectern_core::library::types::{Content, ContentSource};
use relm4::{adw, gtk};

use gtk::gdk::{Key, ModifierType};

use super::tests::{open_on, window_of};
use super::*;
use crate::testing::display::{
    draw_content, press, resize, settle, type_char, wait_for_frames, wait_until,
};
use crate::testing::fixture::Fixture;
use crate::testing::widget_inspection::{find_all_descendants_by_type, find_descendant_by_type};
use crate::testing::ComponentTester;

/// A text of many paragraphs, which scrolls in any window of the tests.
fn long_text() -> Content {
    let markdown = (0..120)
        .map(|n| format!("Paragraph {n}. {}", "Some words of the text. ".repeat(12)))
        .collect::<Vec<_>>()
        .join("\n\n");
    Content {
        markdown,
        plain_text: String::new(),
        words: None,
        paywalled: false,
        direction: None,
        language: None,
        images: Vec::new(),
        source: ContentSource::Local,
        fetched_at: jiff::Timestamp::from_second(1).expect("a time"),
    }
}

/// The window on the real core, with the long article open in the real reader,
/// wide, and its page drawn.
fn reading() -> (
    ComponentTester<Window>,
    adw::ApplicationWindow,
    crate::contract::ItemId,
) {
    reading_in(false)
}

/// The same, and with the window drawn or not: a page that is not drawn is not
/// painted, and a key that moves it is not told (`draw_content`).
fn reading_in(
    drawn: bool,
) -> (
    ComponentTester<Window>,
    adw::ApplicationWindow,
    crate::contract::ItemId,
) {
    let (shell, window, items) = reading_one_of(drawn, &["long.md"]);
    (shell, window, items[0])
}

/// The same, with an article in the library for each of `names`, and the first
/// one open.
fn reading_one_of(
    drawn: bool,
    names: &[&str],
) -> (
    ComponentTester<Window>,
    adw::ApplicationWindow,
    Vec<crate::contract::ItemId>,
) {
    let fixture = Fixture::new();
    let core = fixture.core();
    let items: Vec<_> = names
        .iter()
        .map(|name| {
            let text = format!("# {name}\n\n{}", long_text().markdown);
            let document = lectern_core::facade::input::Document::new(name, text.as_bytes())
                .expect("a document");
            let Ok(lectern_core::facade::answer::Saved::New { item, .. }) =
                fixture.run(core.upload(document))
            else {
                panic!("the document was not saved");
            };
            item
        })
        .collect();
    let item = items[0];
    let shell = open_on(core, fixture);
    let window = window_of(&shell);
    draw_content(&window, drawn);
    resize(&window, 1400, 900);
    shell.send_input(Msg::List(list::Output::Selected(Some(OpenItem {
        id: item,
        archived: false,
        liked: false,
    }))));
    wait_until("the page of the article to be drawn", || {
        shell.process_events();
        shell.model().reader.model().place().is_some()
    });
    wait_for_frames(&window, 2);
    (shell, window, items)
}

fn enter_on_the_list(
    shell: &ComponentTester<Window>,
    window: &adw::ApplicationWindow,
    item: crate::contract::ItemId,
) {
    shell.send_input(Msg::List(list::Output::Activated(item)));
    shell.process_events();
    wait_for_frames(window, 2);
}

/// Whether the keyboard is in the page of the article itself.
fn in_the_page(window: &adw::ApplicationWindow) -> bool {
    GtkWindowExt::focus(window).is_some_and(|focus| focus.is::<webkit6::WebView>())
}

#[gtk::test]
fn enter_gives_the_focus_to_the_page_of_the_article_and_the_place_does_not_move() {
    let (shell, window, item) = reading();
    let before = shell.model().reader.model().place().expect("a place");

    enter_on_the_list(&shell, &window, item);

    wait_until("the focus on the page", || {
        shell.process_events();
        in_the_page(&window)
    });
    let after = shell.model().reader.model().place().expect("a place");
    assert!((after - before).abs() < 0.01, "the place did not move");
}

// --- The comforts of the keys: the size of the text and Reading Settings ---

/// The size of the text that the page was told, in pixels.
fn size_of_the_text(shell: &ComponentTester<Window>) -> f64 {
    shell
        .model()
        .reader
        .model()
        .font_size()
        .and_then(|size| size.trim_end_matches("px").parse().ok())
        .expect("a size of the text")
}

/// Waits for the page to be told a size other than `before`.
fn size_after(shell: &ComponentTester<Window>, before: f64) -> f64 {
    wait_until("the size of the text to change", || {
        shell.process_events();
        (size_of_the_text(shell) - before).abs() > 0.01
    });
    size_of_the_text(shell)
}

/// Whether the popover of the reading settings is open.
fn the_popover_is_open(window: &adw::ApplicationWindow) -> bool {
    find_all_descendants_by_type::<gtk::MenuButton>(window)
        .iter()
        .filter(|button| button.icon_name().as_deref() == Some("font-x-generic-symbolic"))
        .any(|button| button.popover().is_some_and(|popover| popover.is_mapped()))
}

/// Puts the keyboard in the page of the article, or on the list.
fn keyboard_in(shell: &ComponentTester<Window>, window: &adw::ApplicationWindow, article: bool) {
    if article {
        shell.model().reader.model().view_handle().focus();
        wait_until("the keyboard in the page", || {
            shell.process_events();
            in_the_page(window)
        });
    } else {
        shell.model().list.emit(list::Input::Focus);
        shell.process_events();
        settle();
        assert!(!in_the_page(window), "the keyboard is on the list");
    }
}

#[gtk::test]
fn the_size_of_the_text_goes_up_down_and_back_with_the_keys_from_the_article_and_the_list() {
    for article in [true, false] {
        let (shell, window, _) = reading();
        keyboard_in(&shell, &window, article);
        let first = size_of_the_text(&shell);

        press(Key::equal, ModifierType::CONTROL_MASK);
        let larger = size_after(&shell, first);
        assert!(larger > first, "article {article}: Ctrl+= makes it larger");
        press(Key::equal, ModifierType::CONTROL_MASK);
        let larger_still = size_after(&shell, larger);
        assert!(larger_still > larger, "article {article}: and again");

        press(Key::minus, ModifierType::CONTROL_MASK);
        let smaller = size_after(&shell, larger_still);
        assert!(
            smaller < larger_still,
            "article {article}: Ctrl+- makes it smaller"
        );

        press(Key::_0, ModifierType::CONTROL_MASK);
        let reset = size_after(&shell, smaller);
        assert!(
            (reset - first).abs() < 0.01,
            "article {article}: Ctrl+0 is the size it was"
        );
        window.destroy();
    }
}

#[gtk::test]
fn r_opens_the_reading_settings_from_the_article_and_from_the_list() {
    for article in [true, false] {
        let (shell, window, _) = reading();
        keyboard_in(&shell, &window, article);
        assert!(!the_popover_is_open(&window));

        type_char('r');
        wait_until("the popover", || {
            shell.process_events();
            the_popover_is_open(&window)
        });
        window.destroy();
    }
}

#[gtk::test]
fn the_reading_settings_that_close_leave_the_keyboard_in_the_article() {
    for article in [true, false] {
        let (shell, window, _) = reading();
        keyboard_in(&shell, &window, article);
        type_char('r');
        wait_until("the popover", || {
            shell.process_events();
            the_popover_is_open(&window)
        });

        press(Key::Escape, ModifierType::empty());
        wait_until("the keyboard in the page", || {
            shell.process_events();
            !the_popover_is_open(&window) && in_the_page(&window)
        });
        window.destroy();
    }
}

#[gtk::test]
fn r_is_typed_in_the_search_and_opens_nothing_and_ctrl_equal_keeps_the_text() {
    let (shell, window, _) = reading();
    shell.send_input(Msg::Action(Id::Search));
    shell.process_events();
    wait_for_frames(&window, 1);
    let entry: gtk::SearchEntry =
        find_descendant_by_type(shell.model().list.widget()).expect("the search entry");
    entry.grab_focus();
    wait_until("the keyboard in the entry", || {
        shell.process_events();
        GtkWindowExt::focus(&window).is_some_and(|focus| {
            focus.is_ancestor(&entry) || focus == *entry.upcast_ref::<gtk::Widget>()
        })
    });
    let first = size_of_the_text(&shell);

    type_char('r');
    settle();
    assert_eq!(entry.text(), "r", "the letter is typed");
    assert!(!the_popover_is_open(&window), "and it opens nothing");
    // A Ctrl key is not a letter that the entry would take: the size of the text
    // goes on as in the rest of the window, and the entry keeps what was typed.
    press(Key::equal, ModifierType::CONTROL_MASK);
    let larger = size_after(&shell, first);
    assert!(larger > first);
    assert_eq!(entry.text(), "r", "the entry keeps what was typed");
}

#[gtk::test]
fn the_keys_of_the_reading_do_nothing_with_no_article_open() {
    let fixture = Fixture::new();
    let core = fixture.core();
    let shell = open_on(core, fixture);
    let window = window_of(&shell);
    resize(&window, 1400, 900);
    shell.model().list.emit(list::Input::Focus);
    shell.process_events();
    settle();

    type_char('r');
    press(Key::equal, ModifierType::CONTROL_MASK);
    settle();
    assert!(
        !the_popover_is_open(&window),
        "no popover without an article"
    );
}

// --- The keys that read, with the window drawn ---

/// Waits for the place that the page tells to pass `test`, from `before`.
fn place_after(
    shell: &ComponentTester<Window>,
    what: &str,
    before: f64,
    test: impl Fn(f64, f64) -> bool,
) -> f64 {
    wait_until(what, || {
        shell.process_events();
        shell
            .model()
            .reader
            .model()
            .place()
            .is_some_and(|now| test(before, now))
    });
    shell.model().reader.model().place().expect("a place")
}

#[gtk::test]
fn space_page_down_and_page_up_move_the_page_from_where_enter_left_the_keyboard() {
    let (shell, window, item) = reading_in(true);
    enter_on_the_list(&shell, &window, item);
    wait_until("the keyboard in the page", || {
        shell.process_events();
        in_the_page(&window)
    });

    let mut place = shell.model().reader.model().place().expect("a place");
    for (name, key) in [("Space", Key::space), ("Page Down", Key::Page_Down)] {
        press(key, ModifierType::empty());
        place = place_after(&shell, name, place, |before, now| now > before + 0.001);
        assert!(
            in_the_page(&window),
            "{name}: the keyboard stays in the page"
        );
    }
    press(Key::Page_Up, ModifierType::empty());
    place_after(&shell, "Page Up", place, |before, now| now < before - 0.001);
}

#[gtk::test]
fn down_and_up_move_the_scrolled_page_from_where_enter_left_the_keyboard() {
    let (shell, window, item) = reading_in(true);
    enter_on_the_list(&shell, &window, item);
    wait_until("the keyboard in the page", || {
        shell.process_events();
        in_the_page(&window)
    });

    let place = shell.model().reader.model().place().expect("a place");
    for _ in 0..6 {
        press(Key::Down, ModifierType::empty());
    }
    let down = place_after(&shell, "Down", place, |before, now| now > before + 0.0005);
    for _ in 0..6 {
        press(Key::Up, ModifierType::empty());
    }
    place_after(&shell, "Up", down, |before, now| now < before - 0.0005);
}

#[gtk::test]
fn down_moves_the_article_that_came_after_the_one_that_had_the_keyboard() {
    let (shell, window, items) = reading_one_of(true, &["long.md", "other.md"]);
    enter_on_the_list(&shell, &window, items[0]);
    wait_until("the keyboard in the page", || {
        shell.process_events();
        in_the_page(&window)
    });
    let visit = shell.model().reader.model().view_handle().visit();

    // What J and K do: the list selects the other one, and the keyboard stays.
    shell.send_input(Msg::List(list::Output::Selected(Some(OpenItem {
        id: items[1],
        archived: false,
        liked: false,
    }))));
    wait_until("the other article", || {
        shell.process_events();
        let window = shell.model();
        let reader = window.reader.model();
        reader.view_handle().visit() != visit && reader.place().is_some()
    });
    wait_for_frames(&window, 2);
    assert!(in_the_page(&window), "the keyboard stays in the page");

    let place = shell.model().reader.model().place().expect("a place");
    for _ in 0..6 {
        press(Key::Down, ModifierType::empty());
    }
    place_after(&shell, "Down", place, |before, now| now > before + 0.0005);
}
